//! Stream RGB rows directly into each page. The two root objects and four
//! offsets per page are the only PDF state kept across images.
use super::*;
use std::io::{self, BufWriter, Seek, Write};

struct Document<W> {
    out: W,
    offsets: Vec<u64>,
    paper: Option<(f64, f64)>,
}

impl<W: Write + Seek> Document<W> {
    fn new(mut out: W) -> io::Result<Self> {
        out.write_all(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
        let catalog = out.stream_position()?;
        writeln!(out, "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj")?;
        Ok(Self {
            out,
            offsets: vec![catalog, 0],
            paper: None,
        })
    }

    fn page(
        &mut self,
        width: u32,
        height: u32,
        batch: bool,
        rows: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        let (pw, ph) = self.paper.unwrap_or_else(|| {
            if width > height {
                (841.89, 595.28)
            } else {
                (595.28, 841.89)
            }
        });
        let mut scale = (pw / width as f64).min(ph / height as f64);
        if batch {
            // The first readable capture sets A4 orientation for the whole
            // batch. Fit each image independently and never enlarge small ones.
            scale = scale.min(72. / 96.);
        }
        let (w, h) = (width as f64 * scale, height as f64 * scale);
        let content = format!(
            "q\n{w:.4} 0 0 {h:.4} {:.4} {:.4} cm\n/Im Do\nQ\n",
            (pw - w) / 2.,
            (ph - h) / 2.
        );
        let page = self.offsets.len() + 1;
        let out = &mut self.out;
        let p = out.stream_position()?;
        writeln!(
            out,
            "{page} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /Im {} 0 R >> >> /Contents {} 0 R >>\nendobj",
            page + 2,
            page + 1
        )?;
        let c = out.stream_position()?;
        writeln!(
            out,
            "{} 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj",
            page + 1,
            content.len()
        )?;
        let i = out.stream_position()?;
        writeln!(
            out,
            "{} 0 obj\n<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} 0 R >>\nstream",
            page + 2,
            page + 3
        )?;
        let start = out.stream_position()?;
        let mut encoder = flate2::write::ZlibEncoder::new(&mut *out, flate2::Compression::fast());
        rows(&mut encoder)?;
        encoder.finish()?;
        let bytes = out.stream_position()? - start;
        writeln!(out, "\nendstream\nendobj")?;
        let l = out.stream_position()?;
        writeln!(out, "{} 0 obj\n{bytes}\nendobj", page + 3)?;
        self.paper = Some((pw, ph));
        self.offsets.extend([p, c, i, l]);
        Ok(())
    }

    fn finish(mut self) -> io::Result<usize> {
        let count = (self.offsets.len() - 2) / 4;
        if count == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let out = &mut self.out;
        self.offsets[1] = out.stream_position()?;
        write!(out, "2 0 obj\n<< /Type /Pages /Count {count} /Kids [")?;
        for page in 0..count {
            write!(out, "{} 0 R ", page * 4 + 3)?;
        }
        writeln!(out, "] >>\nendobj")?;
        let xref = out.stream_position()?;
        let size = self.offsets.len() + 1;
        writeln!(out, "xref\n0 {size}\n0000000000 65535 f ")?;
        for offset in self.offsets {
            writeln!(out, "{offset:010} 00000 n ")?;
        }
        writeln!(
            out,
            "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
        )?;
        out.flush()?;
        Ok(count)
    }
}

pub(super) fn encode(image: &Snapshot, out: impl Write + Seek) -> io::Result<()> {
    let (width, height, pixels) = image.frame();
    let mut doc = Document::new(out)?;
    doc.page(width, height, false, |encoder| {
        let mut row = vec![0u8; width as usize * 3];
        for input in pixels.chunks_exact(width as usize * 4).rev() {
            for (rgb, bgrx) in row.chunks_exact_mut(3).zip(input.chunks_exact(4)) {
                rgb.copy_from_slice(&[bgrx[2], bgrx[1], bgrx[0]]);
            }
            encoder.write_all(&row)?;
        }
        Ok(())
    })?;
    doc.finish().map(|_| ())
}

/// A single vertical capture has a common physical width throughout. A
/// short first segment must never force landscape or shrink later pages.
pub(in crate::surface) fn paginated(
    item: &gallery::Item,
    ends: &[u32],
    out: impl Write + Seek,
) -> io::Result<usize> {
    let mut doc = Document::new(out)?;
    doc.paper = Some((595.28, 841.89));
    let mut rows = item.rgb_input()?;
    let mut start = 0;
    for &end in ends {
        if end <= start
            || end > item.height
            || u64::from(end - start) * 59528 > u64::from(item.width) * 84189
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        doc.page(item.width, end - start, false, |encoder| {
            for _ in start..end {
                encoder.write_all(rows.next()?)?;
            }
            Ok(())
        })?;
        start = end;
    }
    rows.finish()?;
    doc.finish()
}

pub(in crate::surface) fn history(
    items: &[gallery::Item],
    failed_page: &mut Option<usize>,
    out: BufWriter<&fs::File>,
) -> io::Result<usize> {
    let mut doc = Document::new(out)?;
    for (index, item) in items.iter().enumerate() {
        let mut broken_image = false;
        let result = doc.page(item.width, item.height, true, |encoder| {
            let mut write_failed = false;
            let read = item.rgb_rows(|_, row| {
                let result = encoder.write_all(row);
                write_failed = result.is_err();
                result
            });
            broken_image = read.is_err() && !write_failed;
            read
        });
        if broken_image {
            *failed_page = Some(index);
        }
        result?;
    }
    doc.finish()
}
