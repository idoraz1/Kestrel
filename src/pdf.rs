//! PDF pages rendered with the PDF engine built into Windows (Windows.Data.Pdf),
//! so Kestrel ships no PDF library of its own.
//!
//! A `Doc` is opened and used on one worker thread.

use std::path::Path;

use anyhow::{Result, anyhow};

#[cfg(windows)]
pub struct Doc {
    doc: windows::Data::Pdf::PdfDocument,
}

#[cfg(windows)]
impl Doc {
    pub fn open(path: &Path) -> Result<Doc> {
        use windows::Data::Pdf::PdfDocument;
        use windows::Storage::StorageFile;
        use windows::core::HSTRING;
        // WinRT on this worker thread (harmless if it is already initialised).
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
        }
        let abs = std::path::absolute(path)?;
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(abs.as_os_str()))?.join()?;
        let doc = PdfDocument::LoadFromFileAsync(&file)?.join().map_err(|e| {
            if e.code().0 as u32 == 0x8007_052B { anyhow!("This PDF is password protected") } else { anyhow!("Couldn't open this PDF: {e}") }
        })?;
        Ok(Doc { doc })
    }

    pub fn count(&self) -> u32 {
        self.doc.PageCount().unwrap_or(0)
    }

    /// Page size in PDF points (width, height).
    pub fn page_size(&self, i: u32) -> (f32, f32) {
        self.doc.GetPage(i).and_then(|p| p.Size()).map(|s| (s.Width, s.Height)).unwrap_or((612.0, 792.0))
    }

    /// One page as an image `width` pixels wide (white background).
    pub fn render(&self, i: u32, width: u32) -> Result<egui::ColorImage> {
        use windows::Data::Pdf::PdfPageRenderOptions;
        use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
        let page = self.doc.GetPage(i)?;
        let stream = InMemoryRandomAccessStream::new()?;
        let opts = PdfPageRenderOptions::new()?;
        opts.SetDestinationWidth(width)?;
        page.RenderWithOptionsToStreamAsync(&stream, &opts)?.join()?;
        let size = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(size)?.join()?;
        let mut buf = vec![0u8; size as usize];
        reader.ReadBytes(&mut buf)?;
        let img = image::load_from_memory(&buf)?.to_rgba8();
        Ok(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
    }
}

#[cfg(not(windows))]
pub struct Doc;

#[cfg(not(windows))]
impl Doc {
    pub fn open(_path: &Path) -> Result<Doc> {
        Err(anyhow!("PDF preview needs Windows"))
    }
    pub fn count(&self) -> u32 {
        0
    }
    pub fn page_size(&self, _i: u32) -> (f32, f32) {
        (612.0, 792.0)
    }
    pub fn render(&self, _i: u32, _width: u32) -> Result<egui::ColorImage> {
        Err(anyhow!("PDF preview needs Windows"))
    }
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}
