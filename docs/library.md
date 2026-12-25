# Library: finding and organizing pipelines and workflows

[日本語](library.ja.md)

The **Library** page of the web UI (`hoppin serve`) lists the pipelines and workflows in the folder it was started in, folders inside it included (up to 6 levels): Hoppin definitions (`.toml`) and Apache Hop files (`.hpl`, `.hwf`).

- **Search**: every word must be in the name, description, tags, path, step names or step types. Case, full-width and half-width forms do not matter.
- **Filter**: by folder (with the folders in it), tags (files that have all the chosen ones), kind, and the result of the last run.
- **Sort**: click Name, Last run or Changed; click again for the other direction.

The last run is taken from the run history, which covers runs started in the web UI and by schedules, not `hoppin run` on the command line. Runs from the editor and schedules are noted with the definition's name, not its file: when several files share a name, only a run of exactly the same definition counts, so give each file its own name.

With [users and roles](users.md), people who are not administrators search, filter and sort their own files on the **Workflows** page. It never finds a file by its steps, and permissions cannot be given by tag, because whoever may edit a file can change its tags.

## Tags

Tags are kept in the definition, so they stay with the file in Git and when it is copied:

```toml
name = "Monthly sales"
tags = ["monthly", "sales"]
```

Up to 20 tags of up to 50 characters. They do not change what runs. Set them in the file, in the editor (with nothing selected on the canvas), or with the tag button in the Library, which changes only that line of the file. Apache Hop files cannot have tags: open the file, download it as a Hoppin file and tag that one. Hoppin 0.8.14 and earlier refuse files with `tags`.

## Folders

Folders are the real folders on disk. The move button puts a file in another folder, making it when needed. It never overwrites a file, and moves the state file of incremental inputs (`<name>.state.json`) along. When the folder already has a state file with that name, the file is not moved.

[Roles](users.md) name files and folders by path, so a moved file follows the permissions of the folder it is now in. Only administrators can move files.

Before moving, Hoppin looks for what may break and asks:

- other definitions and tests that name the file;
- relative paths in the file, which `hoppin run` and workflows read from the folder the file is in.

It does not change those paths: correct them after moving. Schedules run a saved copy of the definition, so moving the file does not stop them.
