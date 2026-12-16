//! Two authenticated offers, one private station and a single native paste.
//! Never use the diagnostic station fallback or write anything else to stdout.
use super::*;
use platform_win::session::{Ack, Kind, Offer, Pipe};
use windows_sys::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::{
        Controls::{EM_GETLINECOUNT, EM_GETPASSWORDCHAR, EM_GETSEL, EM_SETSEL},
        Input::KeyboardAndMouse::IsWindowEnabled,
    },
};

const PREPARE: &str = "Highlighter.Native/isolated-edit/v1";
const SAMPLE: &str = "选区 😀\r\n第二行";
const PREFIX: &str = "前[";
const ORIGINAL: &str = "待替换";
const SUFFIX: &str = "]后";
const OTHER: &str = "保留框";

struct Fixture {
    lab: Lab,
    initial: Stamp,
}

fn require(ok: bool) -> io::Result<()> {
    ok.then_some(())
        .ok_or_else(|| io::Error::other("isolated EDIT check failed"))
}

fn owned_edits(lab: &Lab) -> io::Result<()> {
    lab.verify()?;
    require(lab.edit[0] != lab.edit[1])?;
    unsafe {
        let thread = GetCurrentThreadId();
        require(!lab.desktop.is_null() && GetThreadDesktop(thread) == lab.desktop)?;
        for field in lab.edit {
            let mut pid = 0;
            require(
                !field.is_null()
                    && GetWindowThreadProcessId(field, &mut pid) == thread
                    && pid == std::process::id(),
            )?;
            let mut class = [0u16; 16];
            let len = GetClassNameW(field, class.as_mut_ptr(), class.len() as i32);
            let style = GetWindowLongW(field, GWL_STYLE);
            require(
                len == 4
                    && String::from_utf16_lossy(&class[..4]).eq_ignore_ascii_case("EDIT")
                    && style & ES_MULTILINE != 0
                    && style & (ES_READONLY | ES_PASSWORD) == 0
                    && IsWindowVisible(field) == 0
                    && IsWindowEnabled(field) != 0
                    && SendMessageW(field, EM_GETPASSWORDCHAR, 0, 0) == 0,
            )?;
        }
    }
    Ok(())
}

fn field_matches(field: HWND, expected: &str, from: usize, to: usize, lines: isize) -> bool {
    let mut buf = [0u16; 64];
    let units = expected.encode_utf16().count();
    // All fixed fixture offsets fit in EM_GETSEL's two 16-bit return fields.
    unsafe {
        units < buf.len()
            && GetWindowTextLengthW(field) == units as i32
            && GetWindowTextW(field, buf.as_mut_ptr(), buf.len() as i32) == units as i32
            && buf[..units].iter().copied().eq(expected.encode_utf16())
            && SendMessageW(field, EM_GETSEL, 0, 0) == ((to << 16) | from) as isize
            && SendMessageW(field, EM_GETLINECOUNT, 0, 0) == lines
    }
}

impl Fixture {
    fn prepare() -> io::Result<Self> {
        platform_win::initialize().map_err(io::Error::other)?;
        let style =
            WS_POPUP | (ES_MULTILINE | ES_AUTOHSCROLL | ES_AUTOVSCROLL | ES_WANTRETURN) as u32;
        let lab = Lab::with_edits(station::uuid_only, style, 128)?;
        owned_edits(&lab)?;
        let [target, other] = lab.edit;
        let initial = lab.stamp()?;
        // A fresh station need not have a nonzero revision yet. Verify access
        // and the original empty, unowned clipboard without seeding it.
        {
            let _lock = lab.open(other)?;
            require(
                initial.owner.is_null()
                    && lab.stamp()? == initial
                    && unsafe { GetOpenClipboardWindow() == other },
            )?;
            unsafe {
                SetLastError(ERROR_SUCCESS);
                require(CountClipboardFormats() == 0 && GetLastError() == ERROR_SUCCESS)?;
            }
        }
        let start = PREFIX.encode_utf16().count();
        let end = start + ORIGINAL.encode_utf16().count();
        let before = wide(&format!("{PREFIX}{ORIGINAL}{SUFFIX}"));
        unsafe {
            require(
                SetWindowTextW(target, before.as_ptr()) != 0
                    && SetWindowTextW(other, wide(OTHER).as_ptr()) != 0,
            )?;
            SendMessageW(target, EM_SETSEL, start, end as isize);
            SendMessageW(other, EM_SETSEL, 0, 0);
        }
        let fixture = Self { lab, initial };
        fixture.before_paste()?;
        require(fixture.lab.stamp()? == initial)?;
        Ok(fixture)
    }

    fn before_paste(&self) -> io::Result<()> {
        owned_edits(&self.lab)?;
        let [target, other] = self.lab.edit;
        let start = PREFIX.encode_utf16().count();
        require(
            field_matches(
                target,
                &format!("{PREFIX}{ORIGINAL}{SUFFIX}"),
                start,
                start + ORIGINAL.encode_utf16().count(),
                1,
            ) && field_matches(other, OTHER, 0, 0, 1),
        )
    }

    fn deliver(self, received: &str) -> io::Result<()> {
        self.before_paste()?;
        let [target, other] = self.lab.edit;
        require(self.lab.stamp()? == self.initial)?;
        let packet = Packet::text(received);
        let stamp = self
            .lab
            .publish(other, &packet, self.initial)?
            .ok_or_else(|| io::Error::other("clipboard changed"))?;
        self.before_paste()?;
        let mut ticket = Some(Ticket { target, stamp });
        require(self.lab.paste(&mut ticket, target)?)?;
        owned_edits(&self.lab)?;
        let caret = PREFIX.encode_utf16().count() + received.encode_utf16().count();
        require(
            field_matches(
                target,
                &format!("{PREFIX}{received}{SUFFIX}"),
                caret,
                caret,
                2,
            ) && field_matches(other, OTHER, 0, 0, 1)
                && stamp.owner == other
                && self.lab.matches(stamp, &packet)
                && self.lab.stamp()? == stamp,
        )
    }
}

fn reject(pipe: &mut Pipe, stage: &str, error: Option<io::Error>) -> io::Result<()> {
    // Never include payloads, handles, names or other machine-specific context.
    if let Some(error) = error {
        eprintln!("panel-edit rejected during {stage}: {error}");
    } else {
        eprintln!("panel-edit rejected unexpected {stage}");
    }
    pipe.respond(Ack::Rejected)
}

pub(super) fn run() -> io::Result<()> {
    let mut pipe = Pipe::connect(Kind::Panel)?;
    if !matches!(pipe.receive()?, Offer::Text(text) if text == PREPARE) {
        return reject(&mut pipe, "preparation offer", None);
    }
    let fixture = match Fixture::prepare() {
        Ok(fixture) => fixture,
        Err(error) => return reject(&mut pipe, "preparation", Some(error)),
    };
    pipe.respond(Ack::Stored)?;
    match pipe.receive()? {
        Offer::Text(text) if text == SAMPLE => match fixture.deliver(&text) {
            Ok(()) => pipe.respond(Ack::Stored),
            Err(error) => reject(&mut pipe, "delivery", Some(error)),
        },
        _ => reject(&mut pipe, "delivery offer", None),
    }
}
