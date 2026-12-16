//! Single A4 page. Feed RGB rows straight into zlib instead of allocating
//! another full-resolution frame or starting a browser for printing.
use super::*;
use std::io::{self, Seek, Write};

pub(super) fn encode(image: &Snapshot, mut out: impl Write + Seek) -> io::Result<()> {
    let (width, height, pixels) = image.frame();
    let (pw, ph) = if width > height {
        (841.89_f64, 595.28_f64)
    } else {
        (595.28, 841.89)
    };
    let scale = (pw / width as f64).min(ph / height as f64);
    let (w, h) = (width as f64 * scale, height as f64 * scale);
    let content = format!(
        "q\n{w:.4} 0 0 {h:.4} {:.4} {:.4} cm\n/Im Do\nQ\n",
        (pw - w) / 2.,
        (ph - h) / 2.
    );
    out.write_all(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
    let mut offsets = Vec::with_capacity(6);
    for (i,obj) in [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /Im 5 0 R >> >> /Contents 4 0 R >>"),
        format!("<< /Length {} >>\nstream\n{content}endstream",content.len())
    ].iter().enumerate() {
        offsets.push(out.stream_position()?);
        writeln!(out,"{} 0 obj\n{obj}\nendobj",i+1)?;
    }
    offsets.push(out.stream_position()?);
    writeln!(
        out,
        "5 0 obj\n<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length 6 0 R >>\nstream"
    )?;
    let start = out.stream_position()?;
    let mut encoder = flate2::write::ZlibEncoder::new(&mut out, flate2::Compression::fast());
    let mut row = vec![0u8; width as usize * 3];
    for input in pixels.chunks_exact(width as usize * 4).rev() {
        for (rgb, bgrx) in row.chunks_exact_mut(3).zip(input.chunks_exact(4)) {
            rgb.copy_from_slice(&[bgrx[2], bgrx[1], bgrx[0]]);
        }
        encoder.write_all(&row)?;
    }
    encoder.finish()?;
    let size = out.stream_position()? - start;
    writeln!(out, "\nendstream\nendobj")?;
    offsets.push(out.stream_position()?);
    writeln!(out, "6 0 obj\n{size}\nendobj")?;
    let xref = out.stream_position()?;
    writeln!(out, "xref\n0 7\n0000000000 65535 f ")?;
    for offset in offsets {
        writeln!(out, "{offset:010} 00000 n ")?;
    }
    writeln!(
        out,
        "trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )?;
    out.flush()
}
