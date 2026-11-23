> **MX Origin development guide.** Workspace behavior is inherited from original MX. Direct N1 LINK integration is not yet complete or qualified; normal server startup is held. See [current status](origin-status.md). Original MX release numbers below are historical milestones, not Origin releases.

# Module views and layouts

MX Origin stores business information as records, but a module does not have to open as a spreadsheet. An administrator can configure a module’s main workspace independently of its fields, relationships, process and books.

Existing modules keep their Records interface until a layout is explicitly saved. New installations remain blank: no CRM, ERP or demonstration data is created automatically.

## Configure a workspace

1. Go to **Administration → Modules & fields** and select your module. Use **Fields** to define what people enter. Then open **Views & layout**.
2. **Add screens.** Choose one job people need to do, such as **Browse people or items as cards** for a customer directory. Rename the screen and add another for the next job. Drag to reorder or use the arrow buttons. Select the screen that should **Open first**.
3. **Choose what to show.** Choose a screen in the list, then select its columns, card details, or totals. For a form, expand **Arrange the form and record details**, add a section, and choose the fields in it. For example, put Start date and End date under Request dates.
4. **Preview & save.** Select each screen to see its draft in the live preview. This uses the actual workspace screens and the records you can access as administrator. Select **Save workspace layout** when it is ready, then **Open this module** to see the saved workspace.

For a pipeline or approval queue, set up the stages under **Process & actions**. A document library needs a File Attachment field. Accounting and inventory screens use the corresponding book under **Accounting & stock**. Available screens depend on module setup. Other users’ record access still follows their own permissions.

## Available views

| View | Main experience | Prerequisite |
| --- | --- | --- |
| Records | Existing searchable, paged or optional continuous record table | None |
| Pipeline board | One column per process stage, cards and review actions | Enabled process |
| Cards / directory | Searchable cards with configured title and information | Fields configured for useful titles |
| Operations overview | Whole-module totals, stage counts, action inbox and quick-access register | Optional process; summary tiles require configured Column totals |
| Request form | A full-page form using the module’s fields, sections, attachments and form rules | Permission to create records |
| Approval queue | A register with title search, stage filters and review actions | Enabled process |
| Document library | File-bearing records with previews and Office opening | File Attachment field and attachment permission |
| Accounting workspace | Full-page journals, balances and posting tools | Accounting enabled and whole-book access |
| Inventory workspace | Full-page stock balances, reservations and movements | Inventory enabled and whole-book access |

Starting layouts are editable arrangements of these views. CRM opens a pipeline; ERP / operations opens an overview; Accounting opens the journal; Inventory opens stock; DMS opens documents; an information system opens Records. A preset does not create a chart of accounts, configure approval policy or certify a complete ERP/accounting product.

## Leave and time off example

1. Under **Administration → Modules & fields**, configure a **Staff** module. Add a searchable **Full name**, **Employee ID** and **Employment type**. In **Views & layout**, choose **Cards / directory**, set Full name as the title, and select the employment and balance fields people should see. The directory opens a staff record with its authorized linked records.
2. Configure a **Time off requests** module. In **Fields**, add a relationship to Staff and point its display field at Full name. Add a request category with **Leave** and **Time off**, a leave type, start date, end date, requested days, reason and attachments. Use **Form rules** to show the leave type only for Leave. Use a Decimal field for entered days if the organization accepts half-days.
3. Under **Process & actions**, load the **Leave & time off** draft. Choose a searchable text or auto-number field for the queue title. Set the fields required by **Submit request**, review the permitted roles, then enable and save the process. The draft gives team managers and administrators the first two review actions and administrators the final decision. A creator cannot review their own request. The two review stages can be taken by the same eligible reviewer under these defaults.
4. Open **Permissions** and give requesters and reviewers the module access they need. A reviewer needs access to the specific record and Update permission. Creator-only records are accessible to their creator and administrators, so a non-admin reviewer cannot review another user’s creator-only record. Check access under separate requester and reviewer accounts.
5. In **Views & layout**, add a form named **New request**, an approval queue named **Approvals**, and a table named **Request history**. Select **New request** to open first. Preview and save. To file a record, use **Open saved record → Submit request** after saving it. Reviewers find it in **Approvals** and decisions appear in the record’s history.

The example uses an entered value for requested days. Date-based duration, accrual, and deductions from balances require separate rules. Existing relationship rollups filter on saved fields.

## Personal notifications

1. Open the module’s **Notifications** settings. Choose who receives replies, assignments, and approval updates, then select **Save notifications**.
2. Open a saved record and select **Discussion**. Post a reply, reply directly to a person, mention an account with access, or assign the record to someone who can edit it.
3. Open **Dashboard → My inbox**. Search for a record number, title, or sender. Use **Filters** to narrow by module, type, date, or unread state. Open a reply notification to go to that reply.

By default, reply notifications go to the creator, assigned person, and anyone directly replied to or mentioned. Approval actions notify the creator and request review from the assignee when they are eligible. Choose **Everyone who can take the next action** for a shared review queue. Regular field edits refresh the module and appear in record history. They do not create personal alerts. Inbox results recheck current access, including for earlier notifications.

## Pipeline decisions and scalability

Columns follow configured Process & actions, including their stable stage keys and title field. Open a card to review its saved values and use a permitted action. Moving a card visually is not an approval: MX Origin still verifies required information, actor permissions, record revisions and process revisions before committing a decision.

Each stage has a bounded 40-record page with Previous / Next. Directory and document views have real 24-record pages. Pipeline totals are computed on the server, independently of the loaded cards. Overview metrics cover all permission-visible records, not just the quick-access sample. Stage totals use one grouped read rather than downloading every record. At most two stage pages load concurrently.

While a pipeline is open, live changes produce a refresh notice instead of unexpectedly reordering the board during a review. Refresh explicitly to load the latest stage contents.

## Security and saved data

Views are presentation, not access control. Existing server-enforced module grants, creator-only records, restricted fields, attachment permissions and whole-book operator access continue to apply. Shared card titles and summaries must use module-visible fields. Personal bold-field preferences apply to directory information as well as records.

Saving a layout does not alter records, relationships, versions, approvals, attachments or posted balances. Layout changes retain a configuration revision and operator history. A field used in a saved layout cannot be archived until its named view/section dependency is removed or replaced.

Do not treat ordinary numeric overview summaries as an accounting ledger. Authoritative financial balances come from exact posted books. These are configurable workspace views, not tax, payroll, inventory-valuation or regulatory certifications.
