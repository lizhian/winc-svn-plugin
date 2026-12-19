# SVN for Winc

Review and commit Subversion changes in Winc. The plugin ID is `lizhian.svn`. [简体中文](README.zh-CN.md)

## Requirements

Use Winc 0.3.798 or newer, the Subversion CLI (1.14 or newer recommended) and Python 3.9 or newer. No pip packages are required.

- macOS — `brew install subversion python`. Use the command palette to install the `winc` command if needed.
- Linux — `sudo apt install subversion python3` on Debian or Ubuntu, or use your distribution's package manager.
- Windows — install a [Subversion CLI](https://subversion.apache.org/packages.html#windows) and [Python 3](https://www.python.org/downloads/windows/) on PATH.

Verify `svn --version --quiet`, `python3 --version` (Windows uses `python`) and `winc --version` in Winc's terminal. Opening files from the picker and native two-way and three-way views require the Winc CLI.

Enable Plugins and Terminal in Settings → Modules. In Settings → Plugins → Add Plugin, choose the ZIP or load the directory containing `plugin.json`. Enable SVN and review the permissions for `svn` and the Python command restricted to the bundled script. The script invokes SVN and Winc on demand. It installs nothing and starts no service.

## Message language and Windows paths

In Settings → Plugins → SVN, **Script message language** controls helper errors and the Staged and Changelist labels. Auto uses the first nonempty value of `LC_ALL`, `LC_MESSAGES` and `LANG`, then the system locale. Chinese locales use Simplified Chinese. Other locales use English. Choose English or 简体中文 to override detection. SVN keeps its own output language and error codes.

On Windows the plugin locates `winc.exe` one directory above the installed `bin\winc.cmd` launcher. For a portable installation, add the folder containing `winc.exe` to PATH. Checkout supports Unicode destination folders. Some Windows SVN clients reject filenames outside the active code page with `E721113`. Use a client that supports the filename and check working copy status before retrying.

## Quick start

Open the local working copy root containing `.svn`. The toolbar has Changes, Diff, Commit and Update. The tab bar opens Log, and the status bar opens repository information. Search for SVN in the command palette for all commands.

To start a new working copy, use **Check out repository** and enter the URL, parent folder and an unused folder name. Winc opens the new working copy on success. For private repositories, first run **Authenticate with repository** in the terminal. SVN manages its own authentication cache and certificate checks. Keep passwords out of URLs and messages. Background operations run non-interactively.

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| Changes | ⌘0 | Alt+0 |
| Log | ⌘9 | Alt+9 |
| Commit | ⌘K | Ctrl+K |
| Update | ⌘T | Ctrl+T |
| Open the same commit dialog | ⇧⌘K | Ctrl+Shift+K |
| Roll back change at caret | ⌥⌘Z | Ctrl+Alt+Z |

Press Space on a focused picker, select with the arrow keys and confirm with Enter. Reopening a picker refreshes it. In mixed Git/SVN projects disable **Use Git shortcuts** in plugin settings or customize the bindings under Settings → Shortcuts.

## Working with changes

- Pick a changed file to open, compare, revert, stage or unstage it. Staging uses the local SVN changelist `winc-staged`. Staging an unversioned file adds it. For a missing file, Revert restores it and Stage schedules deletion. Stage All skips missing files, unversioned files and other changelists. Unstaging keeps local edits and scheduled additions or deletions.
- Commit defaults to staged files only. You can choose a single change, an existing changelist or all versioned changes including other changelists. New parent directories are included as needed. Empty selections and unresolved conflicts in the chosen scope block the commit.
- Enter a message and preview the diff. **Staging groups files, so changes made after staging are included. Winc saves documents before committing. Commit sends the selected changes directly to SVN.** There is no separate push.
- File menus expose native diffs, history and annotation. The temporary left side of a native diff is read-only. Edit the working file on the right. F7 and Shift+F7 navigate differences. Unified patches also show property changes. The log picker shows recent revisions, authors and summaries. Its limit also applies to log searches.
- Caret rollback works on the UTF-8 editor buffer and can be undone. For a deletion use the following line or the end of the file. **Revert current file** discards saved edits and conflict state after confirmation. Scheduling deletion keeps the local file.
- Update saves documents and postpones conflicts. Use Winc's inline conflict controls or three-way merge, save the result and explicitly mark the conflict resolved. Resolve property and tree conflicts with interactive `svn resolve`.
- Use repository-relative branch paths such as `^/branches/release`. Creating a branch copies the current repository URL at HEAD and commits immediately, excluding local edits. Switching updates the working copy. Preview merges first, then review and commit the result separately. Run cleanup only when no other SVN client is writing to the working copy.

Winc's [declarative plugin API](https://winc.si/zh-cn/manual/plugins/) provides dialogs, tools and menus. The plugin uses these for changes and revisions, and a new document for annotations. Native Git-specific sidebars and commit graphs are outside the v1 API.
