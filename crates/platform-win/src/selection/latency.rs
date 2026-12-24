//! Opt-in diagnostic build only. All timestamps share Windows QPC. Buffer
//! first, then emit once to the debugger so a slow reader cannot distort
//! the UIA retry loop. No text, coordinates, process IDs or window handles.
use std::{fmt::Write, time::Duration};
use windows_sys::Win32::System::{
    Diagnostics::Debug::OutputDebugStringW,
    Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
};

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    Requested,
    Dispatch,
    SpawnBegin,
    SpawnEnd,
    HelperEntry,
    UiaBegin,
    UiaEnd,
    Resolved,
    Ready,
    Stopped,
}

#[derive(Default)]
pub struct Trace {
    marks: [Option<(Stage, u64)>; 10],
    count: usize,
}

fn micros(ticks: i64, frequency: i64) -> Option<u64> {
    if ticks < 0 || frequency <= 0 {
        return None;
    }
    u64::try_from(i128::from(ticks) * 1_000_000 / i128::from(frequency)).ok()
}

fn clock() -> Option<u64> {
    let (mut ticks, mut frequency) = (0, 0);
    if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0
        || unsafe { QueryPerformanceCounter(&mut ticks) } == 0
    {
        return None;
    }
    micros(ticks, frequency)
}

impl Trace {
    fn push(&mut self, stage: Stage, tick: u64) {
        if let Some(mark) = self.marks.get_mut(self.count) {
            *mark = Some((stage, tick));
            self.count += 1;
        }
    }

    pub fn dispatch(age: Duration) -> Self {
        let mut trace = Self::default();
        if let Some(now) = clock() {
            trace.push(
                Stage::Requested,
                now.saturating_sub(age.as_micros().min(u128::from(u64::MAX)) as u64),
            );
            trace.push(Stage::Dispatch, now);
        }
        trace
    }

    pub fn mark(&mut self, stage: Stage) {
        if let Some(now) = clock() {
            self.push(stage, now);
        }
    }

    fn line(&self) -> String {
        let mut line = String::from("Highlighter.Selection.qpc_us");
        for (stage, tick) in self.marks.iter().flatten() {
            let _ = write!(line, " {stage:?}={tick}");
        }
        line
    }

    pub fn publish(&mut self) {
        if self.count == 0 {
            return;
        }
        let wide: Vec<u16> = self.line().encode_utf16().chain([10, 0]).collect();
        unsafe {
            OutputDebugStringW(wide.as_ptr());
        }
        self.marks.fill(None);
        self.count = 0;
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if self.count != 0 {
            self.mark(Stage::Stopped);
            self.publish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_large_counters_without_floating_point_or_overflow() {
        assert_eq!(micros(13_245, 10_000_000), Some(1324));
        assert_eq!(micros(i64::MAX, 1_000_000), Some(i64::MAX as u64));
        assert_eq!(micros(-1, 1), None);
        assert_eq!(micros(0, 0), None);
    }

    #[test]
    fn output_is_bounded_to_stage_names_and_ticks() {
        let mut trace = Trace::default();
        trace.push(Stage::HelperEntry, 12);
        trace.push(Stage::Ready, 63);
        assert_eq!(
            trace.line(),
            "Highlighter.Selection.qpc_us HelperEntry=12 Ready=63"
        );
        for _ in 0..100 {
            trace.push(Stage::Stopped, 64);
        }
        assert_eq!(trace.count, 10);
        trace.count = 0;
    }
}
