// `hoppin rejects replay --execute` run by two people for the same rejected
// row (crates/hoppin-engine/src/recovery.rs).
//
// The row and a marker for the rejected row are one database transaction, and
// the marker is a primary key. The two can give different corrections, also
// ones with different keys, so only the marker keeps the second row out. Any
// process can be killed at any point, and the correction run again.
//
// Each action is something a real `hoppin` process does between two points
// where the tests can hold it (see replay/). "blocked" is a process that
// waits for the other one's transaction.
module corrections {
  // "none", or a broken design: "no-unique-marker", "found-is-success",
  // "separate-marker".
  const BUG: str
  const MAX_KILLS: int

  pure val PROCESSES = Set("r1", "r2")
  // The corrected values.
  pure val VALUES = Set(1, 2)

  // What a process is about to do: "idle", "write" (no marker was there),
  // "transaction" (commit), "blocked", or "mark" (broken design only).
  // `output` is the number of the rejected row.
  type At = { doing: str, output: int }

  var rows: Set[int]          // the corrections in the table
  var marker: int             // the correction the marker is for, 0: none
  var at: str -> At
  var asked: str -> int       // the correction a process was last given
  // How a process last ended: "none", "ok", "failed", "killed".
  var ended: str -> str
  var holder: str             // who has the open write transaction, "": nobody
  var kills: int

  pure val IDLE = { doing: "idle", output: 0 }
  pure def doing(d: str): At = { doing: d, output: 1 }

  // How a process ends that finds the marker of correction `found`.
  pure def answer(found: int, mine: int): str =
    if (found == mine or BUG == "found-is-success") "ok" else "failed"

  action init = all {
    rows' = Set(),
    marker' = 0,
    at' = PROCESSES.mapBy(_ => IDLE),
    asked' = PROCESSES.mapBy(_ => 0),
    ended' = PROCESSES.mapBy(_ => "none"),
    holder' = "",
    kills' = 0,
  }

  action unchanged_db = all { rows' = rows, marker' = marker }

  // `rejects replay --set` starts and looks for the marker.
  action correct = {
    nondet p = PROCESSES.oneOf()
    nondet v = VALUES.oneOf()
    all {
      at.get(p) == IDLE,
      asked' = asked.set(p, v),
      if (marker == 0) all {
        at' = at.set(p, doing("write")),
        ended' = ended,
      } else all {
        at' = at,
        ended' = ended.set(p, answer(marker, v)),
      },
      unchanged_db, holder' = holder, kills' = kills,
    }
  }

  // Sends the row and the marker, up to the COMMIT.
  action write = {
    nondet p = PROCESSES.oneOf()
    all {
      at.get(p).doing == "write",
      // The primary key refuses a marker that is there.
      if (marker != 0 and BUG != "no-unique-marker") all {
        at' = at.set(p, IDLE),
        ended' = ended.set(p, answer(marker, asked.get(p))),
        holder' = holder,
      } else if (holder != "") all {
        at' = at.set(p, doing("blocked")),
        ended' = ended,
        holder' = holder,
      } else all {
        at' = at.set(p, doing("transaction")),
        ended' = ended,
        holder' = p,
      },
      unchanged_db, asked' = asked, kills' = kills,
    }
  }

  // The processes that wait for `p`, once it has committed or is gone.
  pure def waiting(a: str -> At, p: str): Set[str] =
    PROCESSES.filter(q => q != p and a.get(q).doing == "blocked")

  action commit = {
    nondet p = PROCESSES.oneOf()
    val v = asked.get(p)
    val others = waiting(at, p)
    val refused = BUG != "no-unique-marker"
    all {
      at.get(p).doing == "transaction",
      rows' = rows.union(Set(v)),
      if (BUG == "separate-marker") all {
        marker' = marker,
        at' = PROCESSES.mapBy(q =>
          if (q == p) doing("mark")
          else if (others.contains(q)) doing("transaction") else at.get(q)),
        ended' = ended,
        holder' = if (others.size() > 0) others.fold("", (_, q) => q) else "",
      } else if (refused) all {
        marker' = v,
        at' = PROCESSES.mapBy(q =>
          if (q == p or others.contains(q)) IDLE else at.get(q)),
        ended' = PROCESSES.mapBy(q =>
          if (q == p) "ok"
          else if (others.contains(q)) answer(v, asked.get(q)) else ended.get(q)),
        holder' = "",
      } else all {
        marker' = v,
        at' = PROCESSES.mapBy(q =>
          if (q == p) IDLE
          else if (others.contains(q)) doing("transaction") else at.get(q)),
        ended' = ended.set(p, "ok"),
        holder' = others.fold("", (_, q) => q),
      },
      asked' = asked, kills' = kills,
    }
  }

  // Only in the broken design "separate-marker".
  action mark = {
    nondet p = PROCESSES.oneOf()
    all {
      at.get(p).doing == "mark",
      marker' = asked.get(p),
      at' = at.set(p, IDLE),
      ended' = ended.set(p, "ok"),
      rows' = rows, asked' = asked, holder' = holder, kills' = kills,
    }
  }

  // A kill before the COMMIT takes the transaction with it, and a waiting
  // process gets to write.
  action kill = {
    nondet p = PROCESSES.oneOf()
    val others = waiting(at, p)
    all {
      at.get(p) != IDLE,
      kills < MAX_KILLS,
      kills' = kills + 1,
      at' = PROCESSES.mapBy(q =>
        if (q == p) IDLE
        else if (holder == p and others.contains(q)) doing("transaction")
        else at.get(q)),
      ended' = ended.set(p, "killed"),
      holder' = if (holder != p) holder else others.fold("", (_, q) => q),
      unchanged_db, asked' = asked,
    }
  }

  action step = any { correct, write, commit, mark, kill }

  // One rejected row gives at most one row.
  val one_correction = rows.size() <= 1

  // Who is told it worked has their own correction in the table.
  val success_is_what_got_in =
    PROCESSES.forall(p => ended.get(p) == "ok" implies rows.contains(asked.get(p)))

  // The marker is there exactly when its row is.
  val marker_matches = if (marker == 0) rows == Set() else rows.contains(marker)

  // Once the kills stop and someone keeps trying, the row is corrected.
  temporal eventually_all = fair implies eventually(marker != 0)

  temporal fair = and {
    weakFair(correct, all_vars),
    weakFair(write, all_vars),
    weakFair(commit, all_vars),
    weakFair(mark, all_vars),
  }
  val all_vars = (rows, marker, at, asked, ended, holder, kills)
}

// The design as built.
module corrections_ok { import corrections(BUG = "none", MAX_KILLS = 3).* }

// Broken designs: each must violate something (run.sh).
module no_unique_correction { import corrections(BUG = "no-unique-marker", MAX_KILLS = 3).* }
module found_is_success { import corrections(BUG = "found-is-success", MAX_KILLS = 3).* }
module separate_correction { import corrections(BUG = "separate-marker", MAX_KILLS = 3).* }
