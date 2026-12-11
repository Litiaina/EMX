# Workspace Search

Open **Search** from the EMX sidebar, or press **Ctrl+K** (**Command+K** on Mac). Enter a name, record reference, or words you remember from a message or document. **All** shows the best matches in each category. Open **Modules**, **Records**, **Files**, or **Messages** to browse more results in that category.

For example, searching for `data 201` can find those words in an attached scan even when its filename is `scan.pdf`. File results include a text excerpt and, where available, the PDF page, spreadsheet sheet and row, or slide number. Select a filename to open it over Search. Closing the preview keeps your query and results in place. Office documents can open in their own tab. Choose **Go to location** to reach the attachment in its record or conversation, or to find the file in Drive.

EMX applies current module, field, record, Drive sharing, and conversation permissions before showing results or excerpts. Search covers active records, current Drive versions, and accessible conversation messages and files.

Search terms can appear in any order. In records, they can match different searchable fields. For example, `Lopez payroll` can find **Monthly Payroll — Ana López**. Complete names and phrases rank above split-word matches. File content search also accepts an unfinished final word, such as `approved budg`. If a category times out, **All** keeps the results from completed categories and shows which category needs a retry.

## File content and OCR

EMX indexes files in the background after they are saved. Existing files are queued when the search database migration runs. File names are searchable while content is still being processed.

| Content | What EMX indexes |
| --- | --- |
| DOCX and ODT | Document body text |
| XLSX and ODS | Cell text and stored values, by sheet and row |
| PPTX | Slide text |
| TXT, Markdown, CSV, TSV, and LOG | Text |
| PDF | PDF text, with OCR on pages that have no text layer |
| PNG, JPEG, TIFF, and WebP | Text recognized by OCR |

Content indexing processes files up to 32 MiB, up to 20 PDF pages and up to 6,000 populated spreadsheet rows, within a 512 KiB extracted-text budget per file. Larger files and other formats remain searchable by filename. Search uses the extracted words. Scan clarity and the configured recognition languages affect matches.

### Server setup

Install the Poppler command-line tools (`pdftotext` and `pdftoppm`) and Tesseract with the recognition language data on the EMX application servers. The indexer looks for the programs under `/usr/bin`. To use another installation, set `EMX_PDFTOTEXT`, `EMX_PDFTOPPM`, and `EMX_TESSERACT` to their absolute paths in the EMX service environment. The default recognition language is English. Set `EMX_OCR_LANGUAGE` to an installed language or combination such as `eng+fil`, and set `TESSDATA_PREFIX` if the data is outside Tesseract's default location.

OCR runs on the server and works offline. Allow the service account to read its recognition data and write to its private service temporary directory. EMX obtains document bytes from the enrolled N1 server and stores the text index in PostgreSQL. Keep database and recovery point access restricted to your authorized database and backup operators.

The Search page indicates when a PDF or OCR helper is missing. Those files retain filename search, and pending jobs retry after the helper becomes available. EMX logs indexing failures using the internal object ID and a diagnostic category.
