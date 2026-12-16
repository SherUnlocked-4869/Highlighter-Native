//! Single A4 page. Feed RGB rows straight into zlib instead of allocating
//! another full-resolution frame or starting a browser for printing.
use super::*;
use std::{
    fs::OpenOptions,
    io::{self, BufWriter, Seek, Write},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
};
use windows_sys::Win32::UI::Controls::Dialogs::*;

pub(super) fn choose(hwnd: HWND) -> Result<Option<PathBuf>, &'static str> {
    let mut path = vec![0u16; 32768];
    let name = wide("Highlighter.pdf");
    path[..name.len()].copy_from_slice(&name);
    let filter = wide("PDF 文档 (*.pdf)\0*.pdf\0");
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as _,
        hwndOwner: hwnd,
        lpstrFilter: filter.as_ptr(),
        lpstrDefExt: w!("pdf"),
        lpstrTitle: w!("导出 PDF"),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as _,
        Flags: OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR | OFN_EXPLORER,
        ..Default::default()
    };
    unsafe {
        if GetSaveFileNameW(&mut dialog) == 0 {
            return if CommDlgExtendedError() == 0 {
                Ok(None)
            } else {
                Err("无法打开保存对话框")
            };
        }
    }
    let end = path.iter().position(|&n| n == 0).ok_or("无效的文件名")?;
    let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        return Err("请使用 .pdf 扩展名");
    }
    Ok(Some(path))
}

pub(super) fn write(image: Snapshot, path: PathBuf) -> Outcome {
    let parent = path.parent().ok_or("未选择保存位置")?;
    let temp = parent.join(format!(
        ".highlighter-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| "无法写入所选文件夹")?;
    let result =
        encode(&image, BufWriter::with_capacity(65536, &file)).and_then(|_| file.sync_all());
    drop(file);
    if result.is_err() || fs::rename(&temp, &path).is_err() {
        let _ = fs::remove_file(temp);
        return Err("PDF 保存失败，请检查文件占用和目录权限");
    }
    Ok(())
}

fn encode(image: &Snapshot, mut out: impl Write + Seek) -> io::Result<()> {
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
