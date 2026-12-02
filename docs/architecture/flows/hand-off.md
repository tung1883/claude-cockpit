# Hand off a pane

What the desktop app does when a Claude pane is handed to another account.

```mermaid
stateDiagram-v2
    [*] --> checking
    %% code: gui/src-tauri/src/host.rs#hand_off
    checking --> refused : not Claude, or no session yet
    %% code: rust/src/handoff.rs#copy_session
    checking --> refused : session not in its account
    %% code: rust/src/handoff.rs#Lock::take
    checking --> refused : another hand-off is under way
    %% code: rust/src/handoff.rs#compare
    checking --> asking : target already has it
    %% code: rust/src/lib.rs#copy_asking
    asking --> refused : cancelled
    %% code: rust/src/lib.rs#copy_asking
    asking --> starting : same session, used as it is
    %% code: rust/src/handoff.rs#Backed::move_aside
    asking --> copying : replace (what was there is moved aside) or copy as new
    %% code: rust/src/handoff.rs#copy_between
    checking --> copying : session found
    %% code: rust/src/sessiondata.rs#bring_along
    copying --> undone : a copy step fails
    %% code: rust/src/sessiondata.rs#Made::write_transcript
    copying --> starting : transcript written last
    %% code: gui/src-tauri/src/host.rs#hand_off
    starting --> handed_off : new pane starts
    %% code: rust/src/handoff.rs#Copied::undo
    starting --> undone : pane does not start
    undone --> [*]
    refused --> [*]
    handed_off --> [*]
```

When the target has the session already, how the two compare (same, older,
newer, diverged) is shown and the person chooses: cancel, copy it under a new
id, or replace it. A replaced session is moved aside and put back if the
hand-off is undone; it is deleted once the new pane has started.

Undoing removes only what this hand-off made: what the other account held
before stays, though a file it already had under the same name (a file-history
entry of this session, say) is written over, not taken back. One hand-off of a session into an account runs at a time, until
its pane has started; the model below checks why that matters.

```mermaid
sequenceDiagram
    participant app as Desktop app
    participant core as Hand-off
    participant data as Session data
    %% code: gui/src-tauri/src/host.rs#hand_off
    app->>core: copy this session
    %% code: rust/src/handoff.rs#Lock::take
    core->>core: take the lock for this session and account
    %% code: rust/src/sessiondata.rs#bring_along
    core->>data: bring the session's data along, noting what is new
    %% code: rust/src/sessiondata.rs#Made::write_transcript
    data-->>core: transcript written last
    core-->>app: the copy, still locked
    alt the new pane starts
        %% code: gui/src-tauri/src/host.rs#hand_off
        app->>app: remove the old pane
    else it cannot start
        %% code: rust/src/handoff.rs#Copied::undo
        app->>core: take back what the copy made
    end
    Note over core,data: Thinking blocks are removed from copied transcripts
```

<!-- cockpit:model docs/models/handoff.qnt main=locked invariant=safe -->

The model is in `docs/models/handoff.qnt`. Its `unlocked` version, how the
hand-off was without the lock, fails; `docs/models/README.md` says how to see
that.
