//! Cache of created `ibv_ah` objects.
#![allow(unused)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::RwLock;

use lazy_static::lazy_static;
use mini_moka::unsync::Cache as LocalCache;
use moka::sync::Cache as GlobalCache;
use rrddmma::prelude::*;

const LOCAL_CAPACITY: u64 = 64;
const GLOBAL_CAPACITY: u64 = 4096;

/// Node ID and DCT number pair.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(C)]
pub(crate) struct NodeDct {
    /// Node ID.
    pub node: u16,

    /// DCT number.
    pub dct_num: u32,
}

impl NodeDct {
    /// Create a new `NodeDct` instance.
    pub fn new(node: u16, dct_num: u32) -> Self {
        Self { node, dct_num }
    }
}

thread_local! {
    /// Thread-local cache.
    static LOCAL_CACHE: RefCell<LocalCache<NodeDct, QpPeer>> = RefCell::new(LocalCache::new(LOCAL_CAPACITY));
}

lazy_static! {
    /// Shared cache.
    static ref GLOBAL_CACHE: GlobalCache<NodeDct, QpPeer> = GlobalCache::new(GLOBAL_CAPACITY);
    /// Routing info indexed by logical node ID.
    static ref NODE_ENDPOINTS: RwLock<HashMap<u16, QpEndpoint>> = RwLock::new(HashMap::new());
}

/// Register routing endpoint of a logical node.
pub fn register_node_endpoint(node: u16, ep: QpEndpoint) {
    NODE_ENDPOINTS
        .write()
        .expect("failed to lock node endpoint map for write")
        .insert(node, ep);
}

#[inline]
fn endpoint_for(key: NodeDct, qp: &Qp) -> QpEndpoint {
    if let Some(route) = NODE_ENDPOINTS
        .read()
        .expect("failed to lock node endpoint map for read")
        .get(&key.node)
        .copied()
    {
        return QpEndpoint::new(route.gid, route.lid, route.port_num, key.dct_num);
    }

    // Fallback for legacy usage where `node` is treated as LID.
    let (port, gid_idx) = qp.port().expect("QP not bound to local port");
    let gid = if qp.use_global_routing() {
        Some(port.gids()[*gid_idx as usize].gid)
    } else {
        None
    };
    QpEndpoint::new(gid, key.node, port.num(), key.dct_num)
}

/// Get-or-create an address handle in the local cache.
pub fn get_in_local_cache(key: NodeDct, qp: &Qp) -> QpPeer {
    LOCAL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        match cache.get(&key) {
            Some(peer) => peer.clone(),
            None => {
                let ep = endpoint_for(key, qp);
                let peer = qp.make_peer(ep).unwrap();
                cache.insert(key, peer.clone());
                peer
            }
        }
    })
}

/// Get-or-create an address handle in the global cache.
pub fn get_in_global_cache(key: NodeDct, qp: &Qp) -> QpPeer {
    GLOBAL_CACHE.get_with(key, || {
        let ep = endpoint_for(key, qp);
        qp.make_peer(ep).unwrap()
    })
}
