# Timed workflow with a detached descendant

This self-contained case starts a child workflow with a 1,000 ms timeout. The child starts a grandchild without waiting, then waits for five seconds. The grandchild creates `started.txt`, waits two seconds and would create `late.txt`. The parent's failure branch waits three seconds so that a surviving grandchild has time to write.

With Apache Hop 2.20.0 and Hoppin's child-wait implementation, both runs exited successfully, created `started.txt` and did not create `late.txt`. The expected parent action times out and its failure branch runs. This covers cooperative wait actions; it does not establish cancellation behavior for DB, network, shell, or other blocking actions.

To rerun with Hop, copy the three `.hwf` files into a new temporary directory, set `HOP_HOME` to the Hop installation, and run:

```sh
"$HOP_HOME/hop-run.sh" --file="$PWD/parent.hwf" --project=default --runconfig=local
test -f started.txt && test ! -e late.txt
```

Hoppin's corresponding regression test is `hop_timed_parent_cancels_cooperative_detached_grandchild`. Always use separate fresh directories for the two products.
