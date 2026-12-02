//! Co-Producer in the app (slice 10l; Swift `CoProducer*.swift`): the
//! switch in Settings, who is asking and the standing approvals, and the
//! stand-in folders of songs never saved.

pub mod clients;
pub mod metrics;
pub mod settings;
pub mod stand_ins;
pub mod ticker;

pub use clients::{
    ApprovalStore, ClientFacts, ClientIdentity, CodeFacts, MemoryApprovalStore, NoClientFacts,
    StandingApproval, parse_nul_list, parse_proc_args, parse_proc_stat, shown,
    standing_approval_for,
};
pub use settings::{ApprovalRow, CoProducerSettings, CoProducerSink, make_private, support_path};
pub use stand_ins::{StandInFolders, byte_count_file};
