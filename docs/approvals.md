# Change approval

With [users](users.md), an administrator can name folders whose changes need a second person. In those folders the Web UI does not write a definition: it keeps the change until another administrator approves it.

## Set it up

Open **Change approval** (under **More**) and list one folder per line, such as `prod`. `*` means every file. An empty list turns approval off, which is how Hoppin works without this.

## What waits

Saving in the editor, creating a file, changing tags, restoring a [version](versions.md) and applying a [bundle](promote.md) in a listed folder become proposals. The one who made the change is told that it was sent. Files in listed folders cannot be moved, or moved into them.

## Approve or reject

The page lists the proposals. Open one to see what would change, then **Approve** or **Reject**. You cannot approve your own change. A change is refused if the file was changed after it was proposed; propose it again.

A [bundle](promote.md) that holds a file of a listed folder waits as a whole. Approving or rejecting one of its files does the same to all of them. All are written or none: nothing is written if any of them, or a file of the bundle that had no change, was changed in the meantime. An approved change is kept as a version under its author's name, and the [audit log](audit.md) records who approved it.

## Limits

- Any one administrator can change the list of folders, without a second person.
- This covers the Web UI only. Whoever has a shell on the machine can write the files directly.
- It covers saved files. Schedules keep their own copy of what they run, and only administrators make schedules.
- A password written into a definition cannot be proposed unless the file already holds the same one. Use parameters such as `${SALES_PASSWORD}`.
