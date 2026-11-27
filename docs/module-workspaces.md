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
| Record profiles | Expand individual records to read grouped fields, long text and attachments | Attachment access governs file actions |
| Records | Existing searchable, paged or optional continuous record table | None |
| Pipeline board | One column per process stage, cards and review actions | Enabled process |
| Cards / directory | Searchable cards with configured title and information | Fields configured for useful titles |
| Operations overview | Whole-module totals, stage counts, action inbox and quick-access register | Optional process; summary tiles require configured Column totals |
| Request form | A full-page form using the module’s fields, sections, attachments and form rules | Permission to create records |
| Approval queue | A register with title search, stage filters and review actions | Enabled process |
| Document library | File-bearing records with previews and Office opening | File Attachment field and attachment permission |
| Accounting workspace | Full-page journals, balances and posting tools | Accounting enabled and whole-book access |
| Inventory workspace | Full-page stock balances, reservations and movements | Inventory enabled and whole-book access |
| Layout | Search for records on an uploaded blueprint and select areas to open linked records | An image and saved location records |

Starting layouts are editable arrangements of these views. CRM opens a pipeline; ERP / operations opens an overview; Accounting opens the journal; Inventory opens stock; DMS opens documents; an information system opens Record profiles. A preset does not create a chart of accounts, configure approval policy or certify a complete ERP/accounting product.

## Find records on a blueprint

1. Create or select the module that owns the locations. Give each plot, room, or shelf a record with a searchable label such as Plot code. If the records people need to find live in a second module, add a **Relationship** field there that points to the location module.
2. In the location module's **Views & layout**, add **Find records on a plan**. Choose **Next: choose what to show**. In **Blueprint**, upload a PNG, JPEG, WebP or PDF. For a PDF, enter the page number before uploading. MX Origin renders that page into an image on your device and saves the image in Drive.
3. Under **Areas and locations**, choose **Draw an area**, then click each corner in order. Give the area a label and select its location record. Choose **Add area**. Select an existing area to change its outline or label. The coordinates stay aligned when people zoom.
4. Under **Records people can find**, choose the location module itself or a module with a relationship to the locations. Select that relationship, a title field and any additional searchable fields or details to display.
5. For status totals, choose a module-visible **Area status field**. Check the options to include under **Statuses to count as active**. The breakdown follows the Select field’s option order. To put a status such as Pending first on this plan, open **Status count order**, move it up, and save the layout. **Use Select field order** restores the default. Choose **Preview & save → Save workspace layout**.
6. Open the module and type a person's name, other configured search value or area label. Select a match to focus its outline. Click an area or select it from **Go to an area** to see its linked records, active count and status breakdown beneath the plan. Counts update while the area is open and use the records the viewer can access. **Open record** opens the full record.

The published image is shared with people who can read the location module. Use a plan suitable for that audience. Search and record details also respect access to the source module and individual records. The Layout allows up to 1,024 areas per view, with up to 32 corners per area. Images and PDF source files can be up to 20 MiB. A published image stays fixed to its saved version when its Drive copy changes.

## Read a wide record table as a form

Open **Reading settings** above the table. Under **Record layout**, choose **Form view** and select **Save my reading settings**. In **Pages**, records are stacked vertically using the **Records per page** setting. In **Continuous scroll**, keep scrolling to load earlier or later batches of the selected size. Search, filters and sorting still apply. The form shows all available fields, including fields outside the table’s visible columns, and groups them using the module’s record sections. The choice follows your account for this module.

## Read complete records in boxes

In **Views & layout**, add **Read complete records in boxes** and select a record title field. Under **Arrange the form and record details**, group related fields into sections. Set the profile view to **Open first** if you use it most often. In the module, click a record name to expand its information. People with attachment access can preview and download files directly from the record's **Attachments** section.

## Add profile photos to a directory

In **Administration → Modules & fields → Fields**, add a **File attachments** field named **Profile photo** and select **Use as the record's profile photo**. Each module can use one such field. Open a record, choose a PNG, JPEG, WebP or GIF photo up to 5 MiB, and save. It appears on directory cards, record profiles, and in the record header for viewers with attachment and field access. Add **Profile photo** to a Records view’s columns to show it in the table too. Choose another image and save to replace it.

## Leave and time off example

1. Under **Administration → Modules & fields**, configure a **Staff** module. Add a searchable **Full name**, **Employee ID** and **Employment type**. In **Views & layout**, choose **Cards / directory**, set Full name as the title, and select the employment and balance fields people should see. The directory opens a staff record with its authorized linked records.
2. Configure a **Time off requests** module. In **Fields**, add a relationship to Staff and point its display field at Full name. Add a request category with **Leave** and **Time off**, a leave type, start date, end date, requested days, reason and attachments. Use **Form rules** to show the leave type only for Leave. Use a Decimal field for entered days if the organization accepts half-days.
3. Under **Process & actions**, load the **Leave & time off** draft. Choose a searchable text or auto-number field for the queue title. Set the fields required by **Submit request**, review the permitted roles, then enable and save the process. The draft gives team managers and administrators the first two review actions and administrators the final decision. A creator cannot review their own request. The two review stages can be taken by the same eligible reviewer under these defaults.
4. Open **Permissions** and give requesters and reviewers the module access they need. A reviewer needs access to the specific record and Update permission. Creator-only records are accessible to their creator and administrators, so a non-admin reviewer cannot review another user’s creator-only record. Check access under separate requester and reviewer accounts.
5. In **Views & layout**, add a form named **New request**, an approval queue named **Approvals**, and a table named **Request history**. Select **New request** to open first. Preview and save. To file a record, use **Open saved record → Submit request** after saving it. Reviewers find it in **Approvals** and decisions appear in the record’s history.

The example uses an entered value for requested days. Date-based duration, accrual, and deductions from balances require separate rules. Existing relationship rollups filter on saved fields.

## Personal notifications

1. Open the module’s **Notifications** settings. Choose who receives replies, assignments, and approval updates. To notify people about a specific status change, select the status field and enable alerts for the record creator, the assigned person, or both. Choose **Save notifications**.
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
