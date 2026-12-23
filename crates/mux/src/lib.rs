pub mod agent_adapter;
pub mod agent_context;
pub mod approval;
pub mod barn;
pub mod commit_tree;
pub mod edits;
pub mod file_tree;
pub mod git;
pub mod ipc;
pub mod osc;
pub mod pane_io;
pub mod review;
pub mod syntax;
pub mod text_diff;
pub mod wake;
pub mod workspace;

pub use barn::flatten_line;
