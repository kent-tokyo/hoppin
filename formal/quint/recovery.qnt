// `hoppin run --recoverable` and `--resume`
// (crates/hoppin-engine/src/recovery.rs).
//
// The first run saves the rows of every output and then ready.json, and goes
// on to write the outputs in order. Every output's rows and its marker are
// one database transaction; the marker is a primary key. Any process can be
// killed at any point, and the run can be resumed any number of times, also
// by two processes at once.
//
// Each action below is something a real `hoppin` process does between two
// points where the tests can hold it (see replay/), so the same steps can be
// replayed on the program.
module recovery {
  // "none", or a broken design: "separate-marker", "no-unique-marker",
  // "ready-before-rows", "one-marker", "resume-not-ready".
  const BUG: str
  const MAX_KILLS: int

  pure val FIRST = "run"
  pure val RESUMERS = Set("r1", "r2")
  pure val PROCESSES = RESUMERS.union(Set(FIRST))
  pure val OUTPUTS = Set(0, 1)

  // What a process is about to do: "idle", "ready" (save ready.json),
  // "look" (is the marker of `output` there?), "write" (no: write `output`).
  type At = { doing: str, output: int }

  var saved: bool             // the rows of every output are on disk
  var ready: bool             // ready.json is there
  var written: int -> int     // how many times an output's rows were written
  var markers: Set[int]
  var at: str -> At
  // How a process last ended: "none", "ok", "refused", "killed".
  var ended: str -> str
  var kills: int

  pure val IDLE = { doing: "idle", output: 0 }

  // After output `o`: the next one, or a successful end.
  action advance(p: str, o: int): bool =
    if (OUTPUTS.contains(o + 1)) all {
      at' = at.set(p, { doing: "look", output: o + 1 }),
      ended' = ended,
    } else all {
      at' = at.set(p, IDLE),
      ended' = ended.set(p, "ok"),
    }

  pure def markerOf(o: int): int = if (BUG == "one-marker") 0 else o

  action init = all {
    saved' = false,
    ready' = false,
    written' = OUTPUTS.mapBy(_ => 0),
    markers' = Set(),
    at' = PROCESSES.mapBy(_ => IDLE),
    ended' = PROCESSES.mapBy(_ => "none"),
    kills' = 0,
  }

  // The first run saves the rows. It happens once: the directory is new.
  action save_rows = all {
    not(saved),
    ended.get(FIRST) == "none",
    at.get(FIRST) == IDLE,
    if (BUG == "ready-before-rows") all {
      ready' = true, saved' = saved
    } else all {
      ready' = ready, saved' = true
    },
    at' = at.set(FIRST, { doing: "ready", output: 0 }),
    unchanged_db, ended' = ended, kills' = kills,
  }

  action save_ready = all {
    at.get(FIRST).doing == "ready",
    ready' = true,
    saved' = true,
    at' = at.set(FIRST, { doing: "look", output: 0 }),
    unchanged_db, ended' = ended, kills' = kills,
  }

  action unchanged_db = all { written' = written, markers' = markers }
  action unchanged_files = all { saved' = saved, ready' = ready }

  // `--resume` starts. Without ready.json it is refused; asking again before
  // that has changed is left out, or most traces would be nothing else.
  action resume = {
    nondet p = RESUMERS.oneOf()
    all {
      at.get(p) == IDLE,
      ready or ended.get(p) != "refused",
      if (ready or (BUG == "resume-not-ready" and saved)) all {
        at' = at.set(p, { doing: "look", output: 0 }),
        ended' = ended,
      } else all {
        at' = at,
        ended' = ended.set(p, "refused"),
      },
      unchanged_db, unchanged_files, kills' = kills,
    }
  }

  action look = {
    nondet p = PROCESSES.oneOf()
    val o = at.get(p).output
    all {
      at.get(p).doing == "look",
      if (markers.contains(markerOf(o))) advance(p, o)
      else all {
        at' = at.set(p, { doing: "write", output: o }),
        ended' = ended,
      },
      unchanged_db, unchanged_files, kills' = kills,
    }
  }

  // The rows and the marker in one transaction. When another process has
  // written the marker since `look`, the primary key refuses the
  // transaction, and the process goes on with the next output.
  action write = {
    nondet p = PROCESSES.oneOf()
    val o = at.get(p).output
    val rows = if (saved) 1 else 0
    all {
      at.get(p).doing == "write",
      if (BUG == "separate-marker") all {
        written' = written.setBy(o, n => n + rows),
        markers' = markers,
        at' = at.set(p, { doing: "mark", output: o }),
        ended' = ended,
      } else if (markers.contains(markerOf(o)) and BUG != "no-unique-marker") all {
        unchanged_db,
        advance(p, o),
      } else all {
        written' = written.setBy(o, n => n + rows),
        markers' = markers.union(Set(markerOf(o))),
        advance(p, o),
      },
      unchanged_files, kills' = kills,
    }
  }

  // Only in the broken design "separate-marker".
  action mark = {
    nondet p = PROCESSES.oneOf()
    val o = at.get(p).output
    all {
      at.get(p).doing == "mark",
      written' = written,
      markers' = markers.union(Set(markerOf(o))),
      advance(p, o),
      unchanged_files, kills' = kills,
    }
  }

  action end_killed(p: str): bool = all {
    kills < MAX_KILLS,
    kills' = kills + 1,
    at' = at.set(p, IDLE),
    ended' = ended.set(p, "killed"),
    unchanged_db, unchanged_files,
  }

  action kill = {
    nondet p = PROCESSES.oneOf()
    all { at.get(p) != IDLE, end_killed(p) }
  }

  // Killed after the rows and the marker were sent and before COMMIT.
  action kill_in_transaction = {
    nondet p = PROCESSES.oneOf()
    all {
      at.get(p).doing == "write",
      not(markers.contains(at.get(p).output)),
      end_killed(p),
    }
  }

  action step = any {
    save_rows, save_ready, resume, look, write, mark, kill, kill_in_transaction,
  }

  // No output is written twice.
  val at_most_once = OUTPUTS.forall(o => written.get(o) <= 1)

  // A marker means the rows are there.
  val marker_means_written = markers.forall(o => written.get(o) >= 1)

  // A run or a resume that reports success left nothing out.
  val success_is_complete =
    PROCESSES.exists(p => ended.get(p) == "ok") implies
      OUTPUTS.forall(o => written.get(o) >= 1)

  // Nothing is written before ready.json is there.
  val nothing_before_ready =
    not(ready) implies OUTPUTS.forall(o => written.get(o) == 0)

  // Once ready.json is there and the kills stop, every output is written.
  temporal eventually_all =
    fair implies
      always(ready implies eventually(OUTPUTS.forall(o => written.get(o) >= 1)))

  // Processes that are not killed go on, and somebody resumes.
  temporal fair = and {
    weakFair(save_ready, all_vars),
    weakFair(resume, all_vars),
    weakFair(look, all_vars),
    weakFair(write, all_vars),
    weakFair(mark, all_vars),
  }
  val all_vars = (saved, ready, written, markers, at, ended, kills)
}

// The design as built.
module recovery_ok { import recovery(BUG = "none", MAX_KILLS = 3).* }

// Broken designs: each must violate something (run.sh).
module separate_marker { import recovery(BUG = "separate-marker", MAX_KILLS = 3).* }
module no_unique_marker { import recovery(BUG = "no-unique-marker", MAX_KILLS = 3).* }
module ready_before_rows { import recovery(BUG = "ready-before-rows", MAX_KILLS = 3).* }
module one_marker { import recovery(BUG = "one-marker", MAX_KILLS = 3).* }
module resume_not_ready { import recovery(BUG = "resume-not-ready", MAX_KILLS = 3).* }
