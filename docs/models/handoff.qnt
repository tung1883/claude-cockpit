// Handing a session to another account (rust/src/handoff.rs, sessiondata.rs,
// and hand_off in gui/src-tauri/src/host.rs), as steps that can interleave:
// two hand-offs of the same session into the same account can run at once,
// as both the app's commands run in the background.
//
// The other account starts with any of the session's extra files left over
// from before. Any step that writes can fail, and so can starting the pane.
//
// `locked` is the code as it is: one copy of a session into an account at a
// time, held until its pane has started. `unlocked` is how it was; checking it
// finds two copies undoing each other's files, which shows the check can fail.
// See README.md here for how to run them.
module handoff {
  // With the lock that lets one copy of a session into an account run at once.
  const LOCKED: bool

  pure val EXTRAS = Set("subagents", "file-history", "tasks", "prompt")
  pure val COPIES = Set(1, 2)
  pure val ENDED = Set("done", "failed", "refused")

  // The files in the other account.
  var disk: Set[str]
  // What it held before any hand-off.
  var before: Set[str]
  var pc: int -> str
  // Extra files a copy has still to write.
  var todo: int -> Set[str]
  // The one it is writing.
  var current: int -> str
  // What it noted as made by it: absent when it looked.
  var made: int -> Set[str]
  // Which copy holds the lock, 0 for none.
  var holder: int

  action init = {
    nondet leftovers = EXTRAS.powerset().oneOf()
    all {
      disk' = leftovers,
      before' = leftovers,
      pc' = COPIES.mapBy(_ => "start"),
      todo' = COPIES.mapBy(_ => EXTRAS),
      current' = COPIES.mapBy(_ => ""),
      made' = COPIES.mapBy(_ => Set()),
      holder' = 0,
    }
  }

  action moveTo(c: int, step: str): bool = pc' = pc.set(c, step)

  action lock(c: int): bool = all {
    pc.get(c) == "start",
    if (not(LOCKED)) all { moveTo(c, "check"), holder' = holder }
    else if (holder == 0) all { moveTo(c, "check"), holder' = c }
    else all { moveTo(c, "refused"), holder' = holder },
    disk' = disk, before' = before, todo' = todo, current' = current, made' = made,
  }

  // The transcript there already: refused.
  action check(c: int): bool = all {
    pc.get(c) == "check",
    moveTo(c, if (disk.contains("transcript")) "release-refused" else "copy"),
    disk' = disk, before' = before, todo' = todo, current' = current, made' = made, holder' = holder,
  }

  // Looks whether the next file is there, and notes it as its own if not.
  action look(c: int): bool = all {
    pc.get(c) == "copy",
    todo.get(c) != Set(),
    nondet f = todo.get(c).oneOf()
    all {
      current' = current.set(c, f),
      made' = if (disk.contains(f)) made else made.setBy(c, m => m.union(Set(f))),
      moveTo(c, "write"),
    },
    disk' = disk, before' = before, todo' = todo, holder' = holder,
  }

  action write(c: int): bool = all {
    pc.get(c) == "write",
    any {
      all { disk' = disk.union(Set(current.get(c))), todo' = todo.setBy(c, t => t.exclude(Set(current.get(c)))), moveTo(c, "copy") },
      all { disk' = disk, todo' = todo, moveTo(c, "undo") },
    },
    before' = before, current' = current, made' = made, holder' = holder,
  }

  // Last, the transcript: refused if it is there by now.
  action transcript(c: int): bool = all {
    pc.get(c) == "copy",
    todo.get(c) == Set(),
    if (disk.contains("transcript")) all { disk' = disk, made' = made, moveTo(c, "undo") }
    else any {
      all { disk' = disk.union(Set("transcript")), made' = made.setBy(c, m => m.union(Set("transcript"))), moveTo(c, "pane") },
      all { disk' = disk, made' = made, moveTo(c, "undo") },
    },
    before' = before, todo' = todo, current' = current, holder' = holder,
  }

  // The new pane starts, or not.
  action pane(c: int): bool = all {
    pc.get(c) == "pane",
    any { moveTo(c, "release-done"), moveTo(c, "undo") },
    disk' = disk, before' = before, todo' = todo, current' = current, made' = made, holder' = holder,
  }

  // Takes back what it noted as its own.
  action undo(c: int): bool = all {
    pc.get(c) == "undo",
    disk' = disk.exclude(made.get(c)),
    moveTo(c, "release-failed"),
    before' = before, todo' = todo, current' = current, made' = made, holder' = holder,
  }

  action release(c: int): bool = all {
    Set("release-done", "release-failed", "release-refused").contains(pc.get(c)),
    moveTo(c, if (pc.get(c) == "release-done") "done" else if (pc.get(c) == "release-failed") "failed" else "refused"),
    holder' = if (holder == c) 0 else holder,
    disk' = disk, before' = before, todo' = todo, current' = current, made' = made,
  }

  action step = {
    nondet c = COPIES.oneOf()
    any { lock(c), check(c), look(c), write(c), transcript(c), pane(c), undo(c), release(c) }
  }

  // Nothing the account held before is lost.
  val keepsWhatWasThere = before.subseteq(disk)
  // A session that is there is a whole one: the transcript is written last.
  val wholeOrNothing = disk.contains("transcript") implies EXTRAS.subseteq(disk)
  // Once every hand-off has failed or been refused, the account is as it was.
  val failuresLeaveNoTrace = COPIES.forall(c => Set("failed", "refused").contains(pc.get(c))) implies disk == before

  val safe = keepsWhatWasThere and wholeOrNothing and failuresLeaveNoTrace
}

module unlocked {
  import handoff(LOCKED = false).*
}

module locked {
  import handoff(LOCKED = true).*
}
