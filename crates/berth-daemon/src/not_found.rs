use berth_core::host_text;

pub(crate) fn agent() -> String {
    host_text!("daemon.agentNotFound", "agent not found")
}

pub(crate) fn terminal() -> String {
    host_text!("daemon.terminalNotFound", "terminal not found")
}

pub(crate) fn workspace() -> String {
    host_text!("daemon.workspaceNotFound", "workspace not found")
}

pub(crate) fn project() -> String {
    host_text!("daemon.projectNotFound", "project not found")
}

pub(crate) fn worktree() -> String {
    host_text!("daemon.worktreeNotFound", "worktree not found")
}
