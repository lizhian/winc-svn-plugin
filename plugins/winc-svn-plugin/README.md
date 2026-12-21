# SVN for Winc

Review and commit Subversion changes in Winc. The plugin ID is `lizhian.svn`. [简体中文](README.zh-CN.md)

## Requirements

Use Winc 0.3.798 or newer and the Subversion CLI (1.14 or newer recommended).

- macOS — `brew install subversion`. Use the command palette to install the `winc` command if needed.
- Linux — `sudo apt install subversion` on Debian or Ubuntu, or use your distribution's package manager.
- Windows — install a [Subversion CLI](https://subversion.apache.org/packages.html#windows) on PATH.

Verify `svn --version --quiet` and `winc --version` in Winc's terminal. Opening files from the picker and native two-way and three-way views require the Winc CLI.

Plugin commands and CPUI windows share the native `winc-svn-ui` executable. No extra runtime is required. Download the matching version from [Releases](https://github.com/lizhian/winc-svn-plugin/releases). Choose the universal ZIP for macOS 13 or newer, or the x64 ZIP for Windows or Linux. Standalone windows require a graphical desktop.

Close previous SVN windows. Enable Plugins and Terminal in Settings → Modules. Choose one installation method.

- **Registry or Git** — Extract the matching ZIP's `bin` directory to a permanent location, keep executable permissions on macOS and Linux, add that directory to PATH and restart Winc. Upgrade the helper with the plugin. Run `winc-svn-ui --version` in Winc's terminal to confirm version 1.3.2.
- **Plugin ZIP** — Select the downloaded ZIP in Settings → Plugins → Add Plugin. It uses the bundled `bin/winc-svn-ui` executable (`.exe` on Windows) without a separate helper installation.

Review the process permissions for `svn` and `winc-svn-ui svn …`. The native helper calls SVN and Winc on demand. Disable **Use standalone staging and log windows** to use Winc dialogs for the shortcuts. These dialogs still use the helper for file lists and commits.

## Message language and Windows paths

In Settings → Plugins → SVN, **Plugin language** controls the window, helper errors and list labels. Auto uses the first nonempty value of `LC_ALL`, `LC_MESSAGES` and `LANG`, then the system locale. Chinese locales use Simplified Chinese. Other locales use English. Choose English or 简体中文 to override detection. SVN keeps its own output language and error codes. You can also choose a light or dark theme for the standalone windows. Reopen the window for these settings to take effect.

On Windows the plugin locates `winc.exe` one directory above the installed `bin\winc.cmd` launcher. For a portable installation, add the folder containing `winc.exe` to PATH. Checkout supports Unicode destination folders. Some Windows SVN clients reject filenames outside the active code page with `E721113`. Use a client that supports the filename and check working copy status before retrying.

## Quick start

Open the local working copy root containing `.svn`. The toolbar has Changes, Diff, Commit and Update. The tab bar opens Log, and the status bar opens repository information. Search for SVN in the command palette for all commands.

To start a new working copy, use **Check out repository** and enter the URL, parent folder and an unused folder name. Winc opens the new working copy on success. For private repositories, first run **Authenticate with repository** in the terminal. SVN manages its own authentication cache and certificate checks. Keep passwords out of URLs and messages. Background operations run non-interactively.

## Repository information

Click the SVN branch icon in the status bar or run **SVN: Show repository information**. The standalone CPUI window shows the complete `svn info` output for the local working copy root, even while the file tree or search box has focus. Remote workspaces open the output in a Winc text tab.

- Drag to select text across lines. Use ⌘C / Ctrl+C, **Copy selection** or **Copy all**. The read-only report wraps long lines.
- The URL, relative URL and repository root show readable Unicode paths. Copying a selection or the full report preserves the displayed text. **Copy URL** copies the original encoded URL including the branch path. Select the Repository Root value in the report for the root URL.
- Click the icon again to focus and refresh the same window. F5 and ⌘R / Ctrl+R also refresh it. Press Escape to close.

## Shortcuts

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| Focus the changes list | ⌘0 | Alt+0 |
| Log | ⌘9 | Alt+9 |
| Focus the commit message | ⌘K | Ctrl+K |
| Update | ⌘T | Ctrl+T |
| Open the native commit dialog | ⇧⌘K | Ctrl+Shift+K |
| Roll back change at caret | ⌥⌘Z | Ctrl+Alt+Z |

Press Space on a focused picker, select with the arrow keys and confirm with Enter. Reopening a picker refreshes it. In mixed Git/SVN projects disable **Use Git shortcuts** in plugin settings or customize the bindings under Settings → Shortcuts.

## Staging window

The Changes and Commit shortcuts return to the same window for each working copy and preserve your draft. The header shows the repository-relative path and revision of the working copy root. Use the top buttons to view history, refresh, or collapse groups. The list refreshes on focus and periodically in the foreground. Use F5 or ⌘R / Ctrl+R to refresh manually.

- Click a file to compare in Winc, double-click to open it. Use the arrows to navigate, Enter to compare, and ⌘O / Ctrl+O to open. Hover or right-click for more actions. Revert discards saved changes after confirmation.
- Click a checkbox or press Space to toggle staging. Use ⌘ / Ctrl-click for multiple files, Shift-click for a range or ⌘A / Ctrl+A for visible files. A group checkbox stages or unstages its eligible files. Other changelists remain intact. Right-click a conflicted file to open the merge view.
- Checking an untracked file adds it to SVN. Click an untracked folder and confirm to add just that directory, then choose individual files. Staging a missing file requires confirmation to schedule its deletion. **Unstaging preserves scheduled additions and deletions.**
- Group headings show added and removed lines and item counts. Counts may be unavailable for binaries, files over 2 MiB and unreadable diffs. Collapsing a group preserves its staged files.
- Enter a multiline message, preview the staged diff, then use ⌘Enter / Ctrl+Enter to review and confirm the paths. Only `winc-staged` files and required new parents are committed. A changed scope blocks submission. **Save in Winc first. This window commits the latest contents on disk directly to SVN.**

The launcher exits as soon as the staging, log, file history or repository information window is ready. Winc's one-hour background command limit no longer affects these windows. Clicking the button again brings the existing window back. Drafts stay in memory. Closing the staging window asks before discarding a draft, and the window stays open during a commit.

## Log window

- Press ⌘9 / Alt+9 in Winc or the staging window, or click the clock icon. Right-click a file to view its history separately. Each working copy and file reuses its own log window.
- Select a revision to see its full message, changed paths and copy sources. Times use the local time zone. Drag the dividers to resize the panes.
- To read long paths, swipe horizontally or drag the scrollbar at the bottom of **Changed paths**. With the table focused, use the Left and Right arrow keys.
- Press ⌘F / Ctrl+F and type to filter loaded commits. Press Enter or click Search to search the repository history by author, path or message. Use `r123` to look up a revision. **Load older** fetches the next page. The log limit in settings defaults to 50 per page.
- Double-click a revision or path, or press Enter, to open its diff. Use ⌘C / Ctrl+C to copy a revision number or a path. Refresh with F5 or ⌘R / Ctrl+R. Escape clears the search before closing the window.
- Browsing is read-only. If credentials expire, authenticate in Winc first. For text output, use the commands labeled **as text in editor**.

## Native dialogs and other commands

- Pick a changed file to open, compare, revert, stage or unstage it. Staging uses the local SVN changelist `winc-staged`. Staging an unversioned file adds it. For a missing file, Revert restores it and Stage schedules deletion. Stage All skips missing files, unversioned files and other changelists. Unstaging keeps local edits and scheduled additions or deletions.
- Commit defaults to staged files only. You can choose a single change, an existing changelist or all versioned changes including other changelists. New parent directories are included as needed. Empty selections and unresolved conflicts in the chosen scope block the commit.
- Enter a message and preview the diff. **Staging groups files, so changes made after staging are included. Winc saves documents before committing. Commit sends the selected changes directly to SVN.** There is no separate push.
- File menus expose native diffs, history and annotation. The temporary left side of a native diff is read-only. Edit the working file on the right. F7 and Shift+F7 navigate differences. Unified patches also show property changes. The native log picker also supports revision details and diffs.
- Caret rollback works on the UTF-8 editor buffer and can be undone. For a deletion use the following line or the end of the file. **Revert current file** discards saved edits and conflict state after confirmation. Scheduling deletion keeps the local file.
- Update saves documents and postpones conflicts. Use Winc's inline conflict controls or three-way merge, save the result and explicitly mark the conflict resolved. Resolve property and tree conflicts with interactive `svn resolve`.
- Use repository-relative branch paths such as `^/branches/release`. Creating a branch copies the current repository URL at HEAD and commits immediately, excluding local edits. Switching updates the working copy. Preview merges first, then review and commit the result separately. Run cleanup only when no other SVN client is writing to the working copy.

Winc's [declarative plugin API](https://winc.si/zh-cn/manual/plugins/) provides dialogs, tools and menus. The standalone CPUI windows complement the native dialogs. See [Winc #2230](https://github.com/DEEIX-AI/Winc/issues/2230) for the proposal to reuse Winc's built-in commit sidebar.

## License

[MITNC-1.0](LICENSE)
