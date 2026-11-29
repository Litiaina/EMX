use super::WorkerTools;
use anyhow::{Result, bail, ensure};
use quick_xml::{Reader, events::Event};
use std::{
    fs::{self, DirBuilder},
    io::{Cursor, Read},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::Command;
use uuid::Uuid;

const TEXT_LIMIT: usize = 512 * 1024;
const SECTION_LIMIT: usize = 48 * 1024;
const XML_LIMIT: usize = 8 * 1024 * 1024;
const PDF_PAGES: &str = "20";
type Sections = Vec<(String, String)>;

#[derive(Clone, Copy)]
enum Format {
    Text,
    Word,
    Slides,
    Workbook,
    Pdf,
    Image,
}

fn format(name: &str, mime: &str) -> Option<Format> {
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match extension.as_deref() {
        Some("txt" | "md" | "csv" | "tsv" | "log") => Some(Format::Text),
        Some("docx" | "odt") => Some(Format::Word),
        Some("pptx") => Some(Format::Slides),
        Some("xlsx" | "ods") => Some(Format::Workbook),
        Some("pdf") => Some(Format::Pdf),
        Some("png" | "jpg" | "jpeg" | "tiff" | "tif" | "webp") => Some(Format::Image),
        _ => match mime {
            "application/pdf" => Some(Format::Pdf),
            "image/png" | "image/jpeg" | "image/tiff" | "image/webp" => Some(Format::Image),
            "text/plain" => Some(Format::Text),
            _ => None,
        },
    }
}

pub(super) fn supported(name: &str, mime: &str) -> bool {
    format(name, mime).is_some()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("emx-file-search-{}", Uuid::new_v4()));
        DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn push(sections: &mut Sections, budget: &mut usize, label: &str, body: &str) {
    let mut part = String::new();
    for word in body.split_whitespace() {
        // PostgreSQL rejects NUL and ignores words larger than its lexeme limit.
        if word.len() > 1000 || word.contains('\0') {
            continue;
        }
        if part.len() + word.len() + 1 > SECTION_LIMIT {
            sections.push((label.into(), std::mem::take(&mut part)));
        }
        if word.len() + 1 > *budget {
            break;
        }
        *budget -= word.len() + 1;
        if !part.is_empty() {
            part.push(' ');
        }
        part.push_str(word);
    }
    if !part.is_empty() {
        sections.push((label.into(), part));
    }
}

pub(super) async fn sections(
    tools: &WorkerTools,
    name: &str,
    mime: &str,
    data: Vec<u8>,
) -> Result<(Sections, bool)> {
    let Some(format) = format(name, mime) else {
        return Ok((vec![], false));
    };
    let mut results = vec![];
    let mut budget = TEXT_LIMIT;
    match format {
        Format::Text => push(
            &mut results,
            &mut budget,
            "Text",
            &String::from_utf8_lossy(&data),
        ),
        Format::Workbook | Format::Word | Format::Slides => {
            let name = name.to_owned();
            results = tokio::task::spawn_blocking(move || office(format, &name, &data)).await??;
        }
        Format::Image | Format::Pdf => {
            if matches!(format, Format::Pdf) && !tools.pdf_text.is_file()
                || matches!(format, Format::Image) && !tools.ocr.is_file()
            {
                return Ok((results, true));
            }
            let scratch = Scratch::new()?;
            let input = scratch.0.join("source");
            tokio::fs::write(&input, data).await?;
            if matches!(format, Format::Image) {
                let text = ocr(tools, &input, &scratch).await?;
                push(&mut results, &mut budget, "Image text", &text);
            } else {
                let output = scratch.0.join("pages.txt");
                let mut program = Command::new(&tools.pdf_text);
                program
                    .args(["-layout", "-enc", "UTF-8", "-l", PDF_PAGES])
                    .arg(&input)
                    .arg(&output);
                run(program, &scratch).await?;
                let mut waiting = false;
                let raw = tokio::fs::read(output).await?;
                let text = String::from_utf8_lossy(&raw);
                let mut scan_failed = false;
                let started = Instant::now();
                for (page, text) in text.split_terminator('\u{000c}').enumerate() {
                    if budget == 0 || started.elapsed() > Duration::from_secs(100) {
                        break;
                    }
                    let page = page + 1;
                    let label = format!("Page {page}");
                    if !text.trim().is_empty() {
                        push(&mut results, &mut budget, &label, text);
                    } else if !tools.ocr.is_file() || !tools.pdf_image.is_file() {
                        waiting = true;
                    } else {
                        match pdf_ocr(tools, &input, &scratch, page).await {
                            Ok(text) => push(&mut results, &mut budget, &label, &text),
                            Err(_) => scan_failed = true,
                        }
                    }
                }
                if scan_failed && results.is_empty() {
                    bail!("PDF OCR failed");
                }
                return Ok((results, waiting));
            }
        }
    }
    Ok((results, false))
}

async fn pdf_ocr(
    tools: &WorkerTools,
    input: &Path,
    scratch: &Scratch,
    page: usize,
) -> Result<String> {
    let prefix = scratch.0.join("page");
    let image = prefix.with_extension("png");
    let page = page.to_string();
    let mut program = Command::new(&tools.pdf_image);
    program
        .args([
            "-f",
            &page,
            "-l",
            &page,
            "-scale-to",
            "1900",
            "-singlefile",
            "-png",
        ])
        .arg(input)
        .arg(prefix);
    run(program, scratch).await?;
    ocr(tools, &image, scratch).await
}

async fn ocr(tools: &WorkerTools, image: &Path, scratch: &Scratch) -> Result<String> {
    let output = scratch.0.join("ocr");
    let mut program = Command::new(&tools.ocr);
    program
        .arg(image)
        .arg(&output)
        .args(["-l", &tools.language]);
    run(program, scratch).await?;
    let bytes = tokio::fs::read(output.with_extension("txt")).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn run(mut program: Command, scratch: &Scratch) -> Result<()> {
    // Parser processes only need locale, helper library and recognition data
    // settings. Keep application and storage credentials out of their environment.
    program.env_clear();
    for name in [
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "LD_LIBRARY_PATH",
        "TESSDATA_PREFIX",
    ] {
        if let Some(value) = std::env::var_os(name) {
            program.env(name, value);
        }
    }
    program
        .current_dir(&scratch.0)
        .env("TMPDIR", &scratch.0)
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // Limit expansion and address space before the document parser starts.
    unsafe {
        program.pre_exec(|| {
            for (resource, cap) in [
                (libc::RLIMIT_FSIZE, 8 * 1024 * 1024),
                (libc::RLIMIT_AS, 1024 * 1024 * 1024),
            ] {
                let limit = libc::rlimit {
                    rlim_cur: cap,
                    rlim_max: cap,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let status = tokio::time::timeout(Duration::from_secs(12), program.status()).await??;
    ensure!(status.success(), "document helper exited unsuccessfully");
    Ok(())
}

fn office(format: Format, name: &str, data: &[u8]) -> Result<Sections> {
    let mut sections = Vec::new();
    let mut budget = TEXT_LIMIT;
    if matches!(format, Format::Workbook) {
        let sheets =
            crate::api::mx::import_parser::parse(name, data, None).map_err(anyhow::Error::msg)?;
        for sheet in sheets {
            let sheet_name: String = sheet
                .name
                .chars()
                .filter(|ch| !ch.is_control())
                .take(100)
                .collect();
            for row in sheet.rows {
                let text = row
                    .cells
                    .values()
                    .map(|cell| cell.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                push(
                    &mut sections,
                    &mut budget,
                    &format!("Sheet {sheet_name} · Row {}", row.row),
                    &text,
                );
                if budget < 2 || sections.len() >= 6000 {
                    return Ok(sections);
                }
            }
        }
        return Ok(sections);
    }

    let mut archive = zip::ZipArchive::new(Cursor::new(data))?;
    ensure!(archive.len() <= 4096);
    let mut entries: Vec<(String, String, u32)> = Vec::new();
    if matches!(format, Format::Slides) {
        for path in archive.file_names() {
            if let Some(number) = path
                .strip_prefix("ppt/slides/slide")
                .and_then(|path| path.strip_suffix(".xml"))
                .and_then(|number| number.parse::<u32>().ok())
            {
                entries.push((path.into(), format!("Slide {number}"), number));
            }
        }
        entries.sort_unstable_by_key(|entry| entry.2);
    } else if name.to_ascii_lowercase().ends_with(".odt") {
        entries.push(("content.xml".into(), "Document".into(), 0));
    } else {
        entries.push(("word/document.xml".into(), "Document".into(), 0));
    }
    ensure!(!entries.is_empty(), "document has no text parts");
    let mut expanded = 0;
    for (path, label, _) in entries.into_iter().take(128) {
        let entry = archive.by_name(&path)?;
        let mut data = Vec::new();
        entry.take((XML_LIMIT + 1) as u64).read_to_end(&mut data)?;
        expanded += data.len();
        ensure!(data.len() <= XML_LIMIT && expanded <= 32 * 1024 * 1024);
        let body = xml_text(&data, path == "content.xml")?;
        push(&mut sections, &mut budget, &label, &body);
        if budget < 2 {
            break;
        }
    }
    Ok(sections)
}

fn xml_text(data: &[u8], odt: bool) -> Result<String> {
    let mut reader = Reader::from_reader(data);
    let mut output = String::new();
    let mut text_depth = 0u32;
    loop {
        match reader.read_event()? {
            Event::Start(e) if is_text(e.local_name().as_ref(), odt) => text_depth += 1,
            Event::End(e) if is_text(e.local_name().as_ref(), odt) => {
                text_depth = text_depth.saturating_sub(1);
                if odt && text_depth == 0 {
                    output.push(' ');
                }
            }
            Event::Text(e) if text_depth > 0 => output.push_str(&e.decode()?),
            Event::GeneralRef(e) if text_depth > 0 => {
                let reference = format!("&{};", e.decode()?);
                if let Ok(text) = quick_xml::escape::unescape(&reference) {
                    output.push_str(&text);
                }
            }
            Event::End(e) if e.local_name().as_ref() == b"p" => output.push(' '),
            Event::Empty(e)
                if matches!(
                    e.local_name().as_ref(),
                    b"tab" | b"br" | b"line-break" | b"s"
                ) =>
            {
                output.push(' ')
            }
            Event::Eof => return Ok(output),
            _ => {}
        }
    }
}

fn is_text(name: &[u8], odt: bool) -> bool {
    if odt {
        matches!(name, b"p" | b"h")
    } else {
        name == b"t"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_words_split_into_formatting_runs_and_escapes() {
        assert_eq!(
            xml_text(
                br#"<w:p><w:r><w:t>Data</w:t></w:r><w:r><w:t> 201 &amp; legal</w:t></w:r></w:p>"#,
                false
            )
            .unwrap(),
            "Data 201 & legal ",
        );
    }
}
