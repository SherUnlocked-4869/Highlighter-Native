//! Out-of-process telemetry. Missing process instances are not evidence of zero use.
use std::{
    collections::HashMap,
    ptr::{null, null_mut},
};
use windows_sys::Win32::System::Performance::*;

pub struct Query {
    query: PDH_HQUERY,
    counters: [PDH_HCOUNTER; 3],
    buffer: Vec<PDH_FMT_COUNTERVALUE_ITEM_W>,
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

fn owner(name: &str) -> Option<(u32, &str)> {
    let (id, device) = name.strip_prefix("pid_")?.split_once('_')?;
    Some((id.parse().ok()?, device))
}

fn combine(samples: HashMap<String, f64>, busiest: bool) -> f64 {
    if samples.is_empty() {
        return f64::NAN;
    }
    if busiest {
        samples.into_values().fold(0., f64::max)
    } else {
        samples.into_values().sum()
    }
}

impl Query {
    pub fn new() -> Result<Self, u32> {
        let mut handle = null_mut();
        let code = unsafe { PdhOpenQueryW(null(), 0, &mut handle) };
        if code != 0 {
            return Err(code);
        }
        let mut query = Self {
            query: handle,
            counters: [null_mut(); 3],
            buffer: Vec::new(),
        };
        for (counter, path) in query.counters.iter_mut().zip([
            r"\GPU Process Memory(*)\Dedicated Usage",
            r"\GPU Process Memory(*)\Shared Usage",
            r"\GPU Engine(*)\Utilization Percentage",
        ]) {
            let key = platform_win::wide(path);
            let code = unsafe { PdhAddEnglishCounterW(handle, key.as_ptr(), 0, counter) };
            if code != 0 {
                return Err(code);
            }
        }
        Ok(query)
    }
    pub fn collect(&mut self, ids: &[u32]) -> Result<[f64; 3], u32> {
        let code = unsafe { PdhCollectQueryData(self.query) };
        if code != 0 {
            return Err(code);
        }
        let mut result = [f64::NAN; 3];
        for (i, counter) in self.counters.into_iter().enumerate() {
            let mut n = 0;
            let mut ok = false;
            for _ in 0..3 {
                let mut bytes = size_of_val(self.buffer.as_slice()) as u32;
                let dest = if bytes == 0 {
                    null_mut()
                } else {
                    self.buffer.as_mut_ptr()
                };
                let code = unsafe {
                    PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut n, dest)
                };
                if code == PDH_MORE_DATA && bytes <= 16 * 1024 * 1024 {
                    self.buffer.resize(
                        (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
                        Default::default(),
                    );
                    continue;
                }
                if matches!(code, PDH_INVALID_DATA | PDH_CSTATUS_INVALID_DATA) {
                    break;
                }
                if code != 0 {
                    return Err(code);
                }
                ok = true;
                break;
            }
            if !ok {
                continue;
            }
            if n as usize > self.buffer.len() {
                return Err(PDH_INVALID_BUFFER);
            }
            let mut values = HashMap::<String, f64>::new();
            let mut valid = true;
            for item in &self.buffer[..n as usize] {
                // The instance strings live in the same PDH allocation after the items.
                let start = item.szName as usize;
                let end = self.buffer.as_ptr_range().end as usize;
                if start < self.buffer.as_ptr() as usize || start >= end || !start.is_multiple_of(2)
                {
                    return Err(PDH_INVALID_BUFFER);
                }
                let units = unsafe { std::slice::from_raw_parts(item.szName, (end - start) / 2) };
                let Some(len) = units.iter().position(|u| *u == 0) else {
                    return Err(PDH_INVALID_BUFFER);
                };
                let name = String::from_utf16_lossy(&units[..len]);
                let Some((pid, engine)) = owner(&name) else {
                    continue;
                };
                if !ids.contains(&pid) {
                    continue;
                }
                if !matches!(
                    item.FmtValue.CStatus,
                    PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                ) {
                    valid = false;
                    break;
                }
                let value = unsafe { item.FmtValue.Anonymous.doubleValue };
                if !value.is_finite() || value < 0. {
                    valid = false;
                    break;
                }
                *values.entry(engine.to_owned()).or_default() += value;
            }
            if valid {
                result[i] = combine(values, i == 2);
            }
        }
        Ok(result)
    }
}
#[test]
fn separate_adapters_and_absent_instances() {
    assert_eq!(
        owner("pid_101_luid_0_phys_0_eng_1"),
        Some((101, "luid_0_phys_0_eng_1"))
    );
    assert_eq!(owner("_Total"), None);
    assert!(combine(HashMap::new(), false).is_nan());
    let engines = HashMap::from([("gpu0_3D".to_string(), 63.), ("gpu1_copy".to_string(), 51.)]);
    assert_eq!(combine(engines.clone(), true), 63.);
    assert_eq!(combine(engines, false), 114.);
}
