use killa_protocol::{RelayParent, RelayTreePlan, UserId};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct PeerNetNode {
    pub id: UserId,
    pub upload_budget_kbps: u32,
    pub allow_relay: bool,
    pub direct_peers: HashSet<UserId>,
}

impl PeerNetNode {
    /// Compute how many downstream video copies of `stream_bitrate_kbps` this peer can relay
    /// after reserving room for direct 1-hop voice mesh traffic.
    pub fn video_relay_capacity(&self, stream_bitrate_kbps: u32) -> usize {
        if !self.allow_relay {
            return 0;
        }
        let voice_reserve = (self.upload_budget_kbps / 4).min(1_500);
        let usable = self.upload_budget_kbps.saturating_sub(voice_reserve);
        let br = stream_bitrate_kbps.max(1_000);
        (usable / br) as usize
    }
}

/// Compute a minimum-depth adaptive P2P relay tree for one video stream:
/// - **Streamer 1x Rule**: caps the publisher to **1 child** whenever at least one direct neighbor
///   can relay, preventing upload congestion and in-game ping spikes on the streamer!
/// - Highest-upload peers sit closest to the root (e.g. 15 Mbps peer relays 2x for 6 Mbps stream).
/// - Low-upload peers (e.g. 5 Mbps or "Leaf Only") sit at leaves (0 Mbps video relay upload).
/// - Any peer unreachable over direct P2P (Symmetric NAT / CGNAT) or exceeding total group relay
///   capacity is assigned to `RelayParent::EmergencyServer` automatically!
pub fn compute_relay_tree(
    publisher_id: UserId,
    stream_bitrate_kbps: u32,
    nodes: &[PeerNetNode],
) -> RelayTreePlan {
    let mut plan = RelayTreePlan {
        publisher_id,
        stream_bitrate_kbps,
        parent_of: HashMap::new(),
        children_of: HashMap::new(),
        hop_depth: HashMap::new(),
        emergency_peers: Vec::new(),
    };
    plan.hop_depth.insert(publisher_id, 0);

    let by_id: HashMap<UserId, &PeerNetNode> = nodes.iter().map(|n| (n.id, n)).collect();
    let Some(pub_node) = by_id.get(&publisher_id) else {
        return plan;
    };

    let mut remaining_cap: HashMap<UserId, usize> = nodes
        .iter()
        .map(|n| (n.id, n.video_relay_capacity(stream_bitrate_kbps)))
        .collect();

    let viewers: Vec<UserId> = nodes
        .iter()
        .filter(|n| n.id != publisher_id)
        .map(|n| n.id)
        .collect();
    if viewers.is_empty() {
        return plan;
    }

    let mut unplaced: HashSet<UserId> = viewers.iter().copied().collect();
    let mut active_tree: Vec<UserId> = vec![publisher_id];

    // Step 1: Pick the best Level-1 Root Relay directly connected to the streamer.
    // Enforce the Streamer 1x Rule when a peer with capacity >= 1 exists.
    let direct_relay_candidates: Vec<UserId> = viewers
        .iter()
        .copied()
        .filter(|uid| {
            let linked = pub_node.direct_peers.contains(uid)
                && by_id
                    .get(uid)
                    .is_some_and(|n| n.direct_peers.contains(&publisher_id));
            linked && remaining_cap.get(uid).copied().unwrap_or(0) >= 1
        })
        .collect();

    if !direct_relay_candidates.is_empty() {
        let root_relay = *direct_relay_candidates
            .iter()
            .max_by_key(|uid| {
                let n = by_id[uid];
                (
                    remaining_cap[uid],
                    n.direct_peers.len(),
                    n.upload_budget_kbps,
                    std::cmp::Reverse(*uid),
                )
            })
            .unwrap();

        attach_child(&mut plan, publisher_id, root_relay);
        remaining_cap.insert(publisher_id, 0); // Strict 1x upload on streamer!
        unplaced.remove(&root_relay);
        active_tree.push(root_relay);
    } else {
        // Fallback when nobody else can relay (e.g. only 2 peers, or everyone set Leaf Only):
        // Let the streamer use its own remaining capacity directly.
        let pub_cap = pub_node.video_relay_capacity(stream_bitrate_kbps).max(1);
        remaining_cap.insert(publisher_id, pub_cap);
    }

    // Step 2: Iteratively attach remaining unplaced viewers under the shallowest active parent
    // that has remaining upload capacity and a direct P2P link.
    // Prioritize placing higher-capacity peers first so they become intermediate relays for leaves!
    loop {
        if unplaced.is_empty() {
            break;
        }
        let mut sorted_unplaced: Vec<UserId> = unplaced.iter().copied().collect();
        sorted_unplaced.sort_by_key(|uid| {
            let n = by_id[uid];
            (
                std::cmp::Reverse(remaining_cap.get(uid).copied().unwrap_or(0)),
                std::cmp::Reverse(n.upload_budget_kbps),
                std::cmp::Reverse(n.direct_peers.len()),
                *uid,
            )
        });

        let mut placed_any = false;
        for viewer_id in sorted_unplaced {
            let vnode = by_id[&viewer_id];
            // Prefer shallowest hop depth, then most remaining capacity, then highest budget.
            let best_parent = active_tree
                .iter()
                .copied()
                .filter(|&pid| {
                    remaining_cap.get(&pid).copied().unwrap_or(0) > 0
                        && by_id
                            .get(&pid)
                            .is_some_and(|p| p.direct_peers.contains(&viewer_id))
                        && vnode.direct_peers.contains(&pid)
                })
                .min_by_key(|&pid| {
                    let depth = plan.hop_depth.get(&pid).copied().unwrap_or(u8::MAX);
                    let cap = remaining_cap.get(&pid).copied().unwrap_or(0);
                    let bud = by_id[&pid].upload_budget_kbps;
                    (depth, std::cmp::Reverse(cap), std::cmp::Reverse(bud), pid)
                });

            if let Some(pid) = best_parent {
                attach_child(&mut plan, pid, viewer_id);
                if let Some(c) = remaining_cap.get_mut(&pid) {
                    *c = c.saturating_sub(1);
                }
                unplaced.remove(&viewer_id);
                active_tree.push(viewer_id);
                placed_any = true;
                break; // Re-evaluate depths after attaching a new potential relay!
            }
        }

        if !placed_any {
            break;
        }
    }

    // Step 3: Route any unplaceable peer (e.g. Symmetric NAT / CGNAT) via EmergencyServer!
    let mut leftover: Vec<UserId> = unplaced.into_iter().collect();
    leftover.sort_unstable();
    for uid in leftover {
        plan.parent_of.insert(uid, RelayParent::EmergencyServer);
        plan.hop_depth.insert(uid, 1);
        plan.emergency_peers.push(uid);
    }

    plan
}

fn attach_child(plan: &mut RelayTreePlan, parent: UserId, child: UserId) {
    let parent_depth = plan.hop_depth.get(&parent).copied().unwrap_or(0);
    plan.parent_of.insert(child, RelayParent::Direct(parent));
    plan.hop_depth.insert(child, parent_depth.saturating_add(1));
    plan.children_of.entry(parent).or_default().push(child);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_mesh(specs: &[(UserId, u32, bool)]) -> Vec<PeerNetNode> {
        let all: HashSet<UserId> = specs.iter().map(|s| s.0).collect();
        specs
            .iter()
            .map(|&(id, budget, allow)| PeerNetNode {
                id,
                upload_budget_kbps: budget,
                allow_relay: allow,
                direct_peers: all.iter().copied().filter(|&x| x != id).collect(),
            })
            .collect()
    }

    #[test]
    fn realistic_6_peer_home_upload_1x_streamer_tree() {
        // Streamer (1): 10M | Peer 2: 15M (can relay 2x @ 6M) | Peer 3 & 4: 10M (1x each)
        // Peer 5 & 6: 5M (0x leaves!)
        let nodes = full_mesh(&[
            (1, 10_000, true),
            (2, 15_000, true),
            (3, 10_000, true),
            (4, 10_000, true),
            (5, 5_000, true),
            (6, 5_000, true),
        ]);
        let plan = compute_relay_tree(1, 6_000, &nodes);

        // Streamer uploads STRICTLY 1x -> Peer 2!
        assert_eq!(plan.children_of.get(&1), Some(&vec![2]));
        // Peer 2 (15M) relays 2x -> Peers 3 & 4!
        let p2_children = plan.children_of.get(&2).unwrap();
        assert_eq!(p2_children.len(), 2);
        assert!(p2_children.contains(&3) && p2_children.contains(&4));
        // Peers 3 & 4 (10M) each relay 1x -> Leaves 5 & 6!
        assert_eq!(plan.children_of.get(&3).map(|v| v.len()), Some(1));
        assert_eq!(plan.children_of.get(&4).map(|v| v.len()), Some(1));
        // 5M leaves upload 0x video!
        assert!(plan.children_of.get(&5).is_none());
        assert!(plan.children_of.get(&6).is_none());
        // Zero emergency server egress!
        assert!(plan.emergency_peers.is_empty());
        assert_eq!(*plan.hop_depth.values().max().unwrap(), 3);
    }

    #[test]
    fn symmetric_nat_peer_falls_back_to_emergency_server() {
        let mut nodes = full_mesh(&[
            (1, 10_000, true),
            (2, 15_000, true),
            (3, 10_000, true),
            (4, 10_000, true),
            (5, 5_000, true),
            (6, 5_000, true),
        ]);
        // Isolate peer 6 (simulates strict symmetric CGNAT).
        for n in &mut nodes {
            if n.id == 6 {
                n.direct_peers.clear();
            } else {
                n.direct_peers.remove(&6);
            }
        }
        let plan = compute_relay_tree(1, 6_000, &nodes);
        assert_eq!(plan.children_of.get(&1), Some(&vec![2]));
        assert_eq!(plan.emergency_peers, vec![6]);
        assert_eq!(plan.parent_of.get(&6), Some(&RelayParent::EmergencyServer));
        // Everyone else stays 100% P2P!
        for uid in [2u32, 3, 4, 5] {
            assert!(matches!(plan.parent_of.get(&uid), Some(RelayParent::Direct(_))));
        }
    }
}
