# EMX Files workspace

Files brings together published record attachments, Drive files, conversation
attachments and workspace assets. Discovery uses the existing file references
and permission rules for each source.

This is local, unreleased EMX work. It does not complete the backend migration
or enable ordinary server startup. Original MX and N1 source are unchanged.

## Administrator setup

1. Open **Administration → Files access**. Enable Files there to expose the web
   file manager to permitted accounts.
2. Enable it and choose which roles may browse/download.
3. Set non-administrator visibility:
   - **Own files only** (default): record creator, Drive owner, message sender or
     personal asset owner.
   - **Own and authorized shared files**: also discover files already readable
     in their original workspace.
4. Optionally permit ZIP exports. Export roles must also have browse permission.
5. Add individual account overrides as needed. These replace role defaults,
   including an explicit browse denial. Removing an override restores defaults.
   Each override can use its own visibility scope.

Administrator availability follows the workspace-wide enabled setting, not
individual overrides. Original source permissions still apply to administrators.

Settings are revision-checked. Reload after a conflict instead of overwriting
another administrator’s changes.

Files permissions never grant additional source access:

| Source | Server-enforced rule |
| --- | --- |
| Record attachment | Active module, role/account read and attachment grants, creator-only records and restricted fields |
| Drive version | Current inherited account/space grants and no trashed ancestor |
| Conversation attachment | Current membership and undeleted message/file |
| Notification sound | Its account only, including for administrators |
| Photo / logo | Existing source read policy, further narrowed by own-only scope |

Administrators cannot use Files to enter private conversations. Authorization is
applied before grouping folders, searching and paging; restricted folder names
are not sent to the browser. Configured storage paths containing private record
values are not exposed as discovery paths.

## Everyday use

- Choose a location in the left pane. Use Back, Forward, Up and the folder path
  to navigate between workspace folders.
- Tap a name to open a folder or preview a file. With a mouse, click to select
  and double-click to open. Enter opens the focused item. Use checkboxes to
  select files on a touch screen.
- To rename a record attachment, choose **Rename** from its three-dot menu or
  from the attachment row while editing the record. Non-administrators need
  record edit permission and access to the attachment field. EMX preserves the
  attachment link and contents and keeps the previous name in record history.
- Open the source from **Details** to manage other files.
- Search filenames and paths without matching letter case. The search includes
  subfolders in the current location. Start from **All files** to search across
  sources. In Drive, enable
  **Include past Drive versions** to browse previous versions.
- Select files using checkboxes, Ctrl/Cmd-click or Shift-click, then choose
  **Export ZIP**. Folder, search and page changes clear the selection.
- Hover over a preview icon to see the action name. Close a preview with
  Escape, the close icon or by clicking outside it.
  Browser codecs and Office conversion limits still apply. Download the original
  when a format cannot be previewed.

Only current published references are discoverable, plus optional Drive history.
Unfinished uploads, retired assets, deleted records/messages and record-history-
only attachments are not exposed around their source lifecycle. One immutable
object can legitimately appear through several business references.

## Download and export behavior

Short-lived application tickets contain no N1 credentials, roots or LINK keys.
Each use checks current account auth version, Files policy and source access.
Single-file tickets last fifteen minutes and allow repeated byte ranges.
Archive tickets last one minute and are consumed once; request another download
after expiration or consumption.

ZIP preparation:

- Authorizes every selection; a valid/private mixed selection fails as a whole.
- Pins native objects while reading and joins the I/O before releasing pins.
- Rechecks current source permissions during preparation and before response.
- Uses private disk spools in the service’s `TMPDIR`, not whole-file RAM buffers.
  Linux spools are immediately unlinked.
- Returns an archive only after all reads and ZIP finalization succeed. Storage
  or disk-capacity errors do not become apparently successful partial archives.
- Uses distinct safe entry names, with a `manifest.json` mapping archive names
  to application identities and visible source locations. Native keys are absent.

The resource guard is **100 selected files / 8 GiB uncompressed data** and two
simultaneous exports per application process. These are not upload limits.
The server uses cursors and returns fifty entries per page by default. The API
accepts a page size up to one hundred. Search and virtual-folder grouping can
still examine many authorized matches before the server selects a page.
Individual large-file downloads have no archive-size cap. Provide scratch
capacity for complete concurrent archives plus the file currently being added.

The browser download manager owns delivery progress. The UI reports handoff,
not completed delivery, and does not invent an archive-preparation percentage.
This is not a restart-durable background export job: restarting the application
interrupts preparation; request another export. A disconnected caller may finish
bounded admitted preparation before its unused result/spools close. Process-crash
read pins retain EMX’s existing conservative reconciliation limitation.

## SFTP and WebDAV availability

Drive and Files are available in the web workspace. EMX currently has no
SFTP or WebDAV endpoint.

A future adapter would map each login to an EMX account and recheck business
permissions for each listing and download. Files would use the administrator’s
Files policy and original source access rules. Drive would use its existing
sharing grants. A username-and-password challenge requires HTTPS. A client with
no second-factor prompt can use a separately revocable app password if support
is added for MFA accounts. The adapter would route through EMX's catalogue,
with N1 serving authorized objects through EMX.

See [verification](origin-files-workspace-verification.md) for the tested scope
and remaining holds. This feature is not whole-product enterprise certification.
