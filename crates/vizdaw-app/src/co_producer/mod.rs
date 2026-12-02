//! Co-Producer in the app (slice 10l; Swift `CoProducer*.swift`): the
//! switch in Settings, who is asking and the standing approvals, and the
//! stand-in folders of songs never saved.

pub mod approval;
pub mod clients;
pub mod commands;
pub mod metrics;
pub mod settings;
pub mod stand_ins;
pub mod ticker;

pub use clients::{
    ApprovalStore, ClientFacts, ClientIdentity, CodeFacts, MemoryApprovalStore, NoClientFacts,
    StandingApproval, parse_nul_list, parse_proc_args, parse_proc_stat, shown,
    standing_approval_for, unsigned_facts,
};
pub use settings::{ApprovalRow, CoProducerSettings, CoProducerSink, make_private, support_path};
pub use stand_ins::{StandInFolders, byte_count_file};

pub use metrics::CoProducerMetrics;

use std::collections::{BTreeSet, HashMap};

use crate::store::DocId;

/// Everything Co-Producer keeps in the app: the switch, time counting, the
/// stand-in folders, the outward jobs still running and the starter being
/// made (Swift `CoProducerCommands`' statics and the host's settings).
pub struct CoProducer {
    /// The switch, who is asking and the standing approvals.
    pub settings: CoProducerSettings,
    /// Time counting.
    pub metrics: CoProducerMetrics,
    /// The stand-in folders of songs never saved.
    pub stand_ins: StandInFolders,
    /// Outward jobs still running, by document: their files go in the
    /// request's entry when they end.
    pub outward_jobs: HashMap<DocId, BTreeSet<u64>>,
    /// The song a starter project is being made in, until its window is up.
    pub starter: Option<DocId>,
    /// VizDAW's approval sheets, at most one per document: asking, or
    /// refused and waiting for the channel to answer its caller
    /// ([`approval`]).
    pub waiting: HashMap<DocId, approval::ApprovalWait>,
    /// The clock, in unix milliseconds (tests pass a fake).
    pub now: Box<dyn Fn() -> u64>,
}

impl CoProducer {
    /// Co-Producer with no outward job and no starter under way.
    pub fn new(
        settings: CoProducerSettings,
        metrics: CoProducerMetrics,
        stand_ins: StandInFolders,
        now: Box<dyn Fn() -> u64>,
    ) -> Self {
        Self {
            settings,
            metrics,
            stand_ins,
            outward_jobs: HashMap::new(),
            starter: None,
            waiting: HashMap::new(),
            now,
        }
    }
}
