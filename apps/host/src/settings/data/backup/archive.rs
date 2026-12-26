//! Native single-file container, independent of the Electron ZIP format.
//! Header | (u32 length, sealed block)* | sealed manifest | u32 length.
//! Little endian. File boundaries and names live only in the manifest.
//! All records use account DPAPI. Optional password entropy applies to
//! every record, including the manifest. No plaintext staging directory.
use super::*;
use preferences::Blob;
use std::{
    fs::File,
    io::{Seek, SeekFrom},
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_HMAC_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptDeriveKeyPBKDF2,
    BCryptGenRandom,
};
use zeroize::Zeroize;

const MAGIC: &[u8; 8] = b"HNARCH01";
const HEADER: usize = 8 + 1 + 16; // format, password flag, salt
const BLOCK: usize = 1024 * 1024;
const INVALID_FILE: &str = "请选择完整的 Native 单文件备份（.hnbackup）。";
const UNLOCK: &str = "无法解密备份，请检查密码、Windows 账户和文件完整性。";
const PASSWORD: &str = "这份备份需要密码。";
const LIMIT: &str = "备份密码最多 256 个 UTF-16 单元。";
const CRYPTO: &str = "无法保护备份，请检查当前 Windows 账户。";

pub(super) enum Access<'a> {
    Password(&'a str),
    Ticket(&'a [u8]),
}

// Bind records to one archive and position. Sequence 0 is the manifest.
// A ticket is a temporary account-sealed copy sent to the retiring host.
struct Protection(Zeroizing<[u8; HEADER + 32 + 8]>);
impl Protection {
    fn new(header: &[u8; HEADER], access: Access<'_>) -> Result<Self, &'static str> {
        if &header[..8] != MAGIC || header[8] > 1 {
            return Err(INVALID_FILE);
        }
        let mut entropy = Zeroizing::new([0u8; HEADER + 32 + 8]);
        entropy[..HEADER].copy_from_slice(header);
        match access {
            Access::Password(password) if header[8] == 1 => {
                if password.is_empty() {
                    return Err(PASSWORD);
                }
                if password.encode_utf16().count() > 256 {
                    return Err(LIMIT);
                }
                let status = unsafe {
                    BCryptDeriveKeyPBKDF2(
                        BCRYPT_HMAC_SHA256_ALG_HANDLE,
                        password.as_ptr(),
                        password.len() as u32,
                        header[9..].as_ptr(),
                        16,
                        600_000,
                        entropy[HEADER..].as_mut_ptr(),
                        32,
                        0,
                    )
                };
                if status < 0 {
                    return Err(CRYPTO);
                }
            }
            Access::Password(_) => {}
            Access::Ticket(ticket) => {
                let saved = Blob::transform(ticket, false).map_err(|_| UNLOCK)?;
                if saved.data().len() != HEADER + 32 || &saved.data()[..HEADER] != header {
                    return Err(UNLOCK);
                }
                entropy[..HEADER + 32].copy_from_slice(saved.data());
            }
        }
        Ok(Self(entropy))
    }

    fn ticket(&self) -> Result<Vec<u8>, &'static str> {
        Blob::transform(&self.0[..HEADER + 32], true)
            .map(|b| b.data().to_vec())
            .map_err(|_| CRYPTO)
    }

    fn record(&mut self, bytes: &[u8], index: u64, seal: bool) -> Result<Blob, &'static str> {
        self.0[HEADER + 32..].copy_from_slice(&index.to_le_bytes());
        Blob::with_entropy(bytes, seal, &self.0[..]).map_err(|_| if seal { CRYPTO } else { UNLOCK })
    }
}

struct Writer<'a> {
    out: &'a mut File,
    protection: Protection,
    buffer: Zeroizing<Vec<u8>>,
    index: u64,
}
impl Writer<'_> {
    fn flush_block(&mut self) -> Result<(), &'static str> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let sealed = self.protection.record(&self.buffer, self.index, true)?;
        self.buffer.zeroize();
        let n = sealed.data().len();
        if n > BLOCK + 4096 {
            return Err(OUTPUT);
        }
        self.out
            .write_all(&(n as u32).to_le_bytes())
            .and_then(|_| self.out.write_all(sealed.data()))
            .map_err(|_| OUTPUT)?;
        self.index += 1;
        Ok(())
    }

    fn push(&mut self, mut bytes: &[u8]) -> Result<(), &'static str> {
        while !bytes.is_empty() {
            let n = bytes.len().min(BLOCK - self.buffer.len());
            self.buffer.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
            if self.buffer.len() == BLOCK {
                self.flush_block()?;
            }
        }
        Ok(())
    }
}

pub(super) fn write(
    path: PathBuf,
    sources: Vec<Library>,
    mut info: Manifest,
    password: &str,
    cancel: &AtomicBool,
) -> Result<Preview, &'static str> {
    let mut header = [0; HEADER];
    header[..8].copy_from_slice(MAGIC);
    header[8] = u8::from(!password.is_empty());
    if unsafe {
        BCryptGenRandom(
            null_mut(),
            header[9..].as_mut_ptr(),
            16,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } < 0
    {
        return Err(CRYPTO);
    }
    let protection = Protection::new(&header, Access::Password(password))?;
    checkpoint(cancel)?;
    pending::single_file(&path, cancel, |out| {
        out.write_all(&header).map_err(|_| OUTPUT)?;
        let mut writer = Writer {
            out,
            protection,
            buffer: Zeroizing::new(Vec::with_capacity(BLOCK)),
            index: 1,
        };
        for library in sources {
            library.copy(
                |_, _, source, meta| {
                    files::stream_into(source, meta, None, cancel, |b| writer.push(b))
                },
                &mut info.files,
                cancel,
            )?;
        }
        writer.flush_block()?;
        info.validate()?;
        checkpoint(cancel)?;
        let data = Zeroizing::new(serde_json::to_vec(&info).map_err(|_| OUTPUT)?);
        let sealed = writer.protection.record(&data, 0, true)?;
        let n = sealed.data().len() as u64;
        if n > MAX_MANIFEST {
            return Err("备份清单过大，请分模块备份。");
        }
        writer
            .out
            .write_all(sealed.data())
            .and_then(|_| writer.out.write_all(&(n as u32).to_le_bytes()))
            .map_err(|_| OUTPUT)?;
        let mut preview = Preview::new(path.clone(), &info, sealed.data())?;
        preview.total = writer.out.stream_position().map_err(|_| OUTPUT)?;
        preview.archive = Some(writer.protection.ticket()?);
        Ok(preview)
    })
}

fn length(input: &mut impl Read) -> Result<usize, &'static str> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes).map_err(|_| DAMAGED)?;
    Ok(u32::from_le_bytes(bytes) as usize)
}

pub(super) fn load(
    path: &Path,
    access: Access<'_>,
) -> Result<(Manifest, Preview, Reader), &'static str> {
    let parent = gallery::checked_local(path.parent().ok_or(INVALID_FILE)?).map_err(|_| LOCAL)?;
    let _guard = files::lock(&parent).map_err(|_| LOCAL)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(INVALID_FILE)?;
    if name.contains(':') || !name.to_ascii_lowercase().ends_with(".hnbackup") {
        return Err(INVALID_FILE);
    }
    let path = parent.join(name);
    let mut input = files::open(&path).map_err(|_| INVALID_FILE)?;
    let size = input.metadata().map_err(|_| INVALID_FILE)?.len();
    let mut header = [0; HEADER];
    input.read_exact(&mut header).map_err(|_| INVALID_FILE)?;
    input.seek(SeekFrom::End(-4)).map_err(|_| DAMAGED)?;
    let n = length(&mut input)?;
    if n == 0 || n as u64 > MAX_MANIFEST || size < (HEADER + n + 4) as u64 {
        return Err(INVALID_FILE);
    }
    let mut protection = Protection::new(&header, access)?;
    let end = size - n as u64 - 4;
    input.seek(SeekFrom::Start(end)).map_err(|_| DAMAGED)?;
    let mut sealed = vec![0; n];
    input.read_exact(&mut sealed).map_err(|_| DAMAGED)?;
    let clear = protection.record(&sealed, 0, false)?;
    let info: Manifest = serde_json::from_slice(clear.data()).map_err(|_| DAMAGED)?;
    info.validate()?;
    let mut preview = Preview::new(path, &info, &sealed)?;
    preview.total = size;
    preview.archive = Some(protection.ticket()?);
    input
        .seek(SeekFrom::Start(HEADER as u64))
        .map_err(|_| DAMAGED)?;
    let reader = Reader {
        input: input.take(end - HEADER as u64),
        protection,
        index: 1,
        clear: None,
        offset: 0,
    };
    Ok((info, preview, reader))
}

pub(super) struct Reader {
    input: io::Take<File>,
    protection: Protection,
    index: u64,
    clear: Option<Blob>,
    offset: usize,
}
impl Reader {
    fn read_block(&mut self) -> Result<(), &'static str> {
        self.clear = None;
        let n = length(&mut self.input)?;
        if n == 0 || n > BLOCK + 4096 || n as u64 > self.input.limit() {
            return Err(DAMAGED);
        }
        let mut sealed = vec![0; n];
        self.input.read_exact(&mut sealed).map_err(|_| DAMAGED)?;
        let clear = self.protection.record(&sealed, self.index, false)?;
        let size = clear.data().len();
        if size == 0 || size > BLOCK || (size < BLOCK && self.input.limit() != 0) {
            return Err(DAMAGED);
        }
        self.clear = Some(clear);
        self.offset = 0;
        self.index += 1;
        Ok(())
    }

    pub(super) fn transfer(
        &mut self,
        info: &Manifest,
        mut dest: Option<&mut Stage>,
        cancel: &AtomicBool,
    ) -> Result<Option<BackupScope>, &'static str> {
        let mut scope = None;
        if let Some(stage) = &mut dest {
            files::space(&stage.root, info.files.iter().map(|e| e.meta.bytes))?;
            for &module in &info.modules {
                if module != Module::Settings && info.contains(module) {
                    stage.folder(module)?;
                }
            }
        }
        for entry in &info.files {
            checkpoint(cancel)?;
            let mut output = dest
                .as_mut()
                .map(|stage| stage.file(entry.module.folder(), &entry.name))
                .transpose()?;
            let mut remaining = entry.meta.bytes;
            // Manifest::validate bounds this to the size of one local board.
            let mut todo = (entry.module == Module::Todo)
                .then(|| Vec::with_capacity(remaining as usize));
            let mut hash = files::Sha256::new()?;
            while remaining != 0 {
                checkpoint(cancel)?;
                if self
                    .clear
                    .as_ref()
                    .is_none_or(|b| b.data().len() == self.offset)
                {
                    self.read_block()?;
                }
                let data = &self.clear.as_ref().ok_or(DAMAGED)?.data()[self.offset..];
                let n = remaining.min(data.len() as u64) as usize;
                hash.update(&data[..n])?;
                if let Some(bytes) = &mut todo {
                    bytes.extend_from_slice(&data[..n]);
                }
                if let Some(file) = &mut output {
                    file.write_all(&data[..n]).map_err(|_| OUTPUT)?;
                }
                remaining -= n as u64;
                self.offset += n;
            }
            if hash.finish()? != entry.hash {
                return Err(DAMAGED);
            }
            if let Some(bytes) = todo {
                scope = Some(crate::todo::verify_sealed(&bytes)?);
            }
            if let Some(file) = output {
                file.set_modified(entry.meta.modified)
                    .and_then(|_| file.sync_all())
                    .map_err(|_| OUTPUT)?;
                pending::keep_file(file)?;
            }
        }
        if self.input.limit() != 0
            || self
                .clear
                .as_ref()
                .is_some_and(|b| self.offset != b.data().len())
        {
            return Err(DAMAGED);
        }
        checkpoint(cancel)?;
        Ok(scope)
    }
}

pub(super) fn inspect(
    path: &Path,
    access: Access<'_>,
    cancel: &AtomicBool,
) -> Result<Inspection, &'static str> {
    checkpoint(cancel)?;
    let (info, mut preview, mut reader) = load(path, access)?;
    preview.todo = reader.transfer(&info, None, cancel)?;
    Ok(Inspection::Complete(preview))
}
