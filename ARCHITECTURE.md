# Berth

## Clients and daemons

```mermaid
flowchart TB
    Phone[Phone browser] -->|Remote access| Desktop[Desktop app]
    Browser[Web browser] --> Server[berth-server]
    Desktop --> IPC
    Server --> IPC
    CLI[berth CLI] --> IPC
    IPC["Local IPC · MessagePack"] -->|Unix socket| D
    IPC -->|Windows loopback TCP + token| D
    Desktop -. SSH .-> Remote[Remote daemon]
    D[berth daemon] --> PTY[PTYs and replay buffers]
    D --> DB[(SQLite)]
    D --> Git[Git worktrees]
    D -->|Solo| Solo[Embedded hub]
    D -->|Team| Hub[Team hub]
    Others[Other team daemons] --> Hub
```

## Workspaces and sessions

```mermaid
flowchart LR
    W[Workspace] --> P[Project]
    P --> WT[Worktree]
    WT --> S[Session]
    S --> A[Agent]
    S --> T[Plain terminal]
    W --> WW[Workspace Worktree]
    WW -->|Write access| Branch[Project worktree on session branch]
    WW -->|Read access| Link[Link to shared Read Worktree]
```

## Agent status

```mermaid
flowchart LR
    CLI[Agent CLI] -->|Managed hooks| HTTP[Loopback HTTP receiver]
    HTTP --> Status[Daemon status engine]
    PTY[PTY] -->|Progress signals| Status
    Provider[ACP agent] --> Driver[ACP driver]
    Driver --> Status
    Status --> UI[Status indicators]
```
