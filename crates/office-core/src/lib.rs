//! office-core: the shared contract for the agent office.
//! Sources produce `Event`s; the `Reducer` folds them into a `Scene`; the TUI renders the `Scene`.
//! This file is the CONTRACT between parallel workstreams: change it only by agreement.

pub mod model;
pub mod event;
pub mod reducer;
pub mod alerts;
pub mod anim;
pub mod assets;
pub mod config;
pub mod paths;
pub mod rosso;
pub mod term;
pub mod whiteboard;

pub use event::{Event, EventKind, SourceKind};
pub use model::{
    Agent, AgentId, AgentState, Alert, AlertLevel, AutoJob, DispatchMode, FailureInfo, GuardStats, QueueTicket, Report,
    ReportKind, RouterExtra, RouterStatus, Scene, SwarmMember, SwarmTeam, WaveCall, WaveState,
};
pub use reducer::Reducer;
