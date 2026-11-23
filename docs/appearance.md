> **MX Origin development guide.** Workspace behavior is inherited from original MX. Direct N1 LINK integration is not yet complete or qualified; normal server startup is held. See [current status](origin-status.md). Original MX release numbers below are historical milestones, not Origin releases.

# Appearance and compact workspaces

[Documentation index](README.md)

This design is an **unreleased development preview**. Committing or pushing its
source does not announce RC.11 or change the version of any deployed MX Origin server.

## Origin theme

Origin uses a white canvas, cool neutral surfaces and indigo actions. Dark and
System modes use the same spacing, type hierarchy and control styles. An
organization can choose a palette, theme, interface font, default text size,
corner style, density, and content width under **Administration → Deployment →
Workspace appearance**. The font choices use installed typefaces and work
offline. **Personal settings** can override each of these appearance choices
independently or inherit the administrator default. The selected interface font
also applies to MX Office controls. Documents keep their own typefaces.

Desktop navigation starts expanded and can collapse to an icon rail. The same
navigation opens as a drawer on narrow screens. Dashboard, modules, Drive,
Collaboration and Administration share the same page headings and controls.

Files opens in a list with location shortcuts and up to three recently added
files. File-type filters apply to the current location and search. Use **Filters**
to switch to tiles or include past Drive versions. Select a row for preview,
download, details or ZIP export, depending on your access. Administrators manage
workspace policy and account overrides under **Administration → Files access**.

## Module workspace

- A compact title/action row replaces the large repeated workspace banner.
- Slim view tabs retain the organization's configured names and order.
- The **Info** button beside the module name expands the full module and current
  view descriptions. Click again to collapse them. Instructions are not deleted.
- Pipeline stages use subtle stage backgrounds and raised record cards. **Open & review**
  still opens the saved record and its permitted process actions; moving a card
  is not an approval.
- Directories put identity and title on one row. Full field values remain readable.
- Operations, document libraries and inline books use the same surface, border
  and typography rules. The existing Records view, paging and optional continuous
  scroll remain available.

Record dialogs remain anchored while process/file information loads, rather
than moving their Close button. Keyboard focus stays within the dialog. Escape
closes it subject to the existing save/upload/queued-file guards; this does not
bypass pending-save checks or discard queued files.

## Personal readability

Open **Personal settings → Typography** to use Standard, Large, Extra large or
200%. Text sizing and interface sizing remain separate controls. Light, Dark and
Use system setting remain supported. A personal accent overrides the administrator
accent until the user chooses **Use administrator default** under Accent color.

Module **Options → Reading settings** controls personal bold fields and column
appearance. In a module without configured workspace tabs, use its existing
**Reading settings** button.

1. Find the field by name.
2. Check **Bold** to emphasize its label and value in tables, forms and history.
3. For record tables choose **Plain text** or **Badge**, then a color.
4. **Automatic** uses any configured color for that choice. Other badges use a
   stable category color. Select and Yes/No fields use badges by default.
   Attachments keep file controls.
5. Review the sample and choose **Save my reading settings**. The setting follows
   your account on other browsers. **Use default** removes a field's display/color
   override; bold remains a separate choice.

These settings affect only your view. They do not change field types, stored
record values, other users' views, permissions or exports. If another window
changes the same module's preferences, MX Origin rejects the stale save and asks you to
reload. Unsaved appearance/module-creation drafts require confirmation before
outside-click, Escape or Close discards them. The module browser itself can close
with Escape or a click outside and returns focus to its opener.

Tables use readable sentence-case headers, quiet horizontal row rules, numeric
alignment and labeled category badges instead of a dense spreadsheet grid.
Long values wrap or use the existing internal scroll surfaces; enlargement is
not implemented by shrinking the workspace or truncating data.

## Style a module or a decision

- In **Administration → Modules & fields**, open **New module** or an existing
  module's **Module details**. Pick a visible icon and a color. The navigation
  sample updates as you work.
- For a Select field, open **Form rules → Configure form rules** and expand a
  choice. Assign its **Badge color**. For example, an information system could
  create a Decision field with a Denied choice and choose Red for it.
- To style an actual approval outcome, open **Process & actions → Stages**.
  Choose a color for your own decision stage. Configure the action and who may
  take it separately. The stage label and color appear in the approval queue,
  pipeline and open record.

New views/dialogs use short entrance fades with no delayed exit, scroll animation
or duplicate mounted views. Both the OS **Reduce motion** setting and MX Origin's own
reduced-motion setting disable these effects.

Color-token contrast tests and real-browser reflow checks support local review;
they are not an accessibility certification of every configured module. Review
your organization's actual fields, long names, permissions, devices and preferred
text sizes before adopting a new frontend.

## Local verification and release boundary

Source changes stay in the original MX Origin repository. Generated bundles, test
databases, browser profiles and the populated preview stay on the project HDD.
The published frontend, release assets and production deployments are not replaced.
See [TESTING.md](../TESTING.md) for the final local evidence and known limits.
