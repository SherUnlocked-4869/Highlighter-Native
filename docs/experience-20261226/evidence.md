# 四组离线复核

[返回优化建议](README.md) · 2026-12-26 · Windows x64 · Rust 1.100.1 · 源码 `6a78724613df`，与评审时 `ecf0890f27b5` 的程序文件一致

采用 `rustc --test` 的四个独立小程序。输入全部合成，未启动 Highlighter、访问真实剪贴板、调用模型、接入 Everything、捕获桌面或操作音频设备。**7 个测试用于记录当前行为和试验数据，其中的断言也覆盖预期重现的异常结果。** 以后修复时应更新期望值。不能把下述结果理解为产品回归通过或实机故障率。

| 对应建议 | 本轮执行了什么 | 不能推出什么 |
|---|---|---|
| [A1](README.md#protect) | 四个方向各做干净和受遮挡两次拼接，对比成品像素 | 真实通知以何种概率进图，或窗口检查能防住所有遮挡 |
| [A2](README.md#protect) | WAV 头部修复、模拟报错和成功线程的收尾 | 某款设备一定会断连，或副本一定能无损混音 |
| [B5](README.md#daily) | 同一查询、不同模拟数据版本与服务实例，包含刷新状态 | 真实 Everything 的响应速度或索引更新时机 |
| [D1](README.md#performance) | 从既有 192 行计时中复核 5,000 条的分组，另测合成文本的候选量 | 改造后实际耗时、加密文件大小或真实用户语言分布 |

<a id="strip"></a>
## A1　满分接缝仍会拼入遮挡

直接使用 [Frame](../../apps/host/src/surface/long/matcher.rs#L195-L246)、[Session::append_frame](../../apps/host/src/surface/long/worker.rs#L140-L235) 与 [Roll 的条带写入和像素还原](../../apps/host/src/surface/long/store.rs#L175-L353)。绕过取屏和窗口，仅保留内存路径。临时文件分支在试验中强制报错，防止把本次结论外推到大图落盘。

- 生成长度 450、横截面宽 240 的灰度条纹。起始种子 350，每行先执行 `seed = (1664525 × seed + 1013904223) mod 2³²`，取高 8 位填满一行，透明度为 255。横向时按列处理。
- 正向两帧分别取第 [0,360) 与 [90,450) 行。改动组仅将第二帧内 [310,340) 行改为灰度 238。逆向交换两帧，改动第二帧 [20,50) 行。干净组不修改。两帧重叠长度均为 270。
- 每组从空会话开始，逐个 BGRA 像素与预期完整条纹比较。表中“位置”为从零开始的接缝坐标。

| 新增边 | 位移 | 位置 | 成品尺寸 | 干净 / 改动分数 | 干净 / 改动错误像素 |
|---|---:|---:|---|---|---|
| 下 | +90 | 360 | 240×450 | 100 / 100 | 0 / 7,200 |
| 上 | −90 | 90 | 240×450 | 100 / 100 | 0 / 7,200 |
| 右 | +90 | 360 | 450×240 | 100 / 100 | 0 / 7,200 |
| 左 | −90 | 90 | 450×240 | 100 / 100 | 0 / 7,200 |

算法对位移的判断是正确的。缺口在于位移匹配不能证明新增像素来自原窗口。后续应把外部窗口遮挡和网页自身变化分开测，避免强行拒收正常滚动。

<a id="wav"></a>
## A2　音轨修复和报错清理存在顺序问题

使用[写 WAV 头的代码](../../apps/host/src/recording/audio.rs#L146-L156)，生成 48 kHz、单声道、16 位 PCM 静音文件，RIFF 与 data 长度字段初始为零。对每种长度用两份内容相同的独立输入。一份由[现有恢复函数](../../apps/host/src/recording/recovery.rs#L102-L181)处理，另一份送入[真实收尾分支](../../apps/host/src/recording.rs#L1512-L1522)，由测试线程返回错误。文件命名和音频来源为模拟，未运行录制器。

| 数据字节 | 满足 2 字节对齐 | 恢复函数生成副本 | 报错后该轨文件仍在 | 成功对照轨保留 |
|---:|---|---|---|---|
| 96,000 | 是，恰好 1 秒 | 是，头部已改，原数据不变 | 否 | 是 |
| 95,999 | 否，缺 1 字节 | 是，长度字段已改 | 否 | 是，测试只检查分支选择 |
| 0 | 是，无有效样本 | 否 | 否 | 本行未放入对照轨 |

**关键区分**　两个函数各自对不同副本执行。当前错误收尾路径不会先替该轨调用修复函数。95,999 字节样本说明结构能修复不等于内容可以播放。后续需要检查格式、采样对齐和真实时长，不能把头部修复成功当作可交付的判断条件。

<a id="files"></a>
## B5　状态刷新没有使同实例的结果过期

保留 [status](../../apps/host/src/local_search.rs#L875-L906)、[query_with_status](../../apps/host/src/local_search.rs#L938-L1005)、原查询缓存和排序归一化。用内存模拟连接探测与文件服务。实例 41、42、43 始终报告服务正常、已加载，变动后都先调用 `status()`。“请求数”只统计查询正文的后端调用，不含连接探测。

| 步骤 | 实例 | demo 实际条数 | 查询词 | 返回条数 | 累计请求数 |
|---|---:|---:|---|---:|---:|
| 首次 | 41 | 1 | demo | 1 | 1 |
| 新增后改搜 | 41 | 2 | other | 0 | 2 |
| 同实例切回 | 41 | 2 | demo | **1** | 2 |
| 换实例 | 42 | 2 | demo | 2 | 3 |
| 文件删完后重查 | 42 | 0 | demo | **2** | 3 |
| 再换实例 | 43 | 0 | demo | 0 | 4 |

两个粗体结果均未重新请求。问题发生在客户端复用缓存的分支，模拟后端已经有新结果。真实 UI 还会在[重新激活时判断是否发起查询](../../apps/ui/src/local_search.rs#L390-L403)，本试验只覆盖实际进入查询后的情形。

<a id="clipboard"></a>
## D1　相邻字符能排除多少剪贴板候选

先从 5,000 条记录的样本中，按场景和算法重新分组核对[制包前原始计时](../experience-20261225/clipboard-final.csv)。5,000 条时，混合分批首个可用结果约 **8.9 ms**（32 轮），末条命中首次可用约 **1,264 ms**（8 轮），无命中完成约 **1,273 ms**（8 轮），均为中位数。这些是旧代码的合成计时，不含实际绘制和输入防抖。以下另做的试验只计算有多少条需继续复核。

- 每组 5,000 条。按[现有稀疏样本](../../apps/ui/src/clipboard/search/tests.rs#L164-L176)生成“存档文本”重复 36 次、序号及尾部标签，只有末条为“稀有目标”，其余为“标有目稀”。另一组特意把非目标尾部换成“稀有/有目/目标”。
- 变化较多的组使用相同随机递推式，种子 350，依次生成 160、512、2,048 字三组。每个字符取 U+4E00 加种子的高 11 位，每 500 条在末尾追加目标。用于观察位图趋于饱和的情况，不代表真实文本分布。
- 调用原 [Record::letters](../../apps/ui/src/clipboard/history/archive/records.rs#L65-L95)。仅在其允许继续时，试验性检查相邻字符对是否可能出现。表头为**每条额外**占用的原始字节。所有行均逐条核对真实子串，所列合成样本没有漏查。

| 语料 | 查询 | 真命中 | 现有候选 | +16 B | +32 B | +64 B | +128 B |
|---|---|---:|---:|---:|---:|---:|---:|
| 稀疏 | 稀有目标 | 1 | 5,000 | 867 | 1 | 1 | 1 |
| 稀疏 | 稀有稀有 | 0 | 5,000 | 7 | 0 | 0 | 0 |
| 稀疏 | 稀 | 5,000 | 5,000 | 5,000 | 5,000 | 5,000 | 5,000 |
| 稀疏 | 文本 | 5,000 | 5,000 | 5,000 | 5,000 | 5,000 | 5,000 |
| 160 字 | 稀有目标 | 10 | 1,268 | 625 | 127 | 31 | 14 |
| 160 字 | 稀有 | 10 | 2,521 | 1,772 | 1,152 | 691 | 364 |
| 512 字 | 稀有目标 | 10 | 4,677 | 4,486 | 3,002 | 1,169 | 276 |
| 512 字 | 稀有 | 10 | 4,836 | 4,738 | 4,164 | 3,002 | 1,889 |
| 2,048 字 | 稀有目标 | 10 | 5,000 | 5,000 | 4,992 | 4,732 | 3,244 |
| 2,048 字 | 稀有 | 10 | 5,000 | 5,000 | 4,997 | 4,912 | 4,329 |
| 字对分散 | 稀有目标 | 1 | 5,000 | 5,000 | 5,000 | 5,000 | 5,000 |

候选数量与解密次数不同。[已有预览命中](../../apps/ui/src/clipboard/search.rs#L89-L104)可免读部分原文。试验没有更改摘要格式、测试真实归档写入、访问系统剪贴板或测出加速倍数。分散字对、超长文本和单字反例应跟正例一起进入后续回归。

## 复核脚本

下面的代码适用于仓库根目录下的 PowerShell 7 和 Windows x64 Rust 工具链。通过 Git 读取固定提交的源文件，行号只针对该版本。每次新建一个本仓库内的 `.tmp-gh-review-…` 目录，所有测试文件都在该目录内。脚本会输出目录位置，保留该次合成样本和测试程序供检查。不会修改项目源文件。本轮已从此处提取代码复跑，7 项断言测试结果与上述记录一致。

<details>
<summary>展开 4 组离线试验的完整 PowerShell 代码</summary>

```powershell
& {
$ErrorActionPreference = 'Stop'
$revision = '6a78724613dfee8ed97a4e84e42f29f5aca0449d'
function Read-ReviewSource([string]$path) {
    $lines = git cat-file blob "$($revision):$path"
    if ($LASTEXITCODE -ne 0 -or -not $lines) { throw "Missing source $path" }
    $lines
}
function Invoke-ReviewFixture([string]$name, [string[]]$lines) {
    $inputFile = Join-Path $dir "$name.rs"
    $outputFile = Join-Path $dir "$name.exe"
    Set-Content -LiteralPath $inputFile -Encoding utf8NoBOM -Value $lines
    rustc --edition=2024 --test -C opt-level=2 -C debuginfo=0 -o $outputFile $inputFile
    if ($LASTEXITCODE -ne 0) { throw "Fixture did not compile: $name" }
    & $outputFile --nocapture --test-threads=1
    if ($LASTEXITCODE -ne 0) { throw "Unexpected result: $name" }
}
if (-not (Test-Path -LiteralPath 'apps/host/src/surface/long/matcher.rs')) { throw 'Run from the repository root' }
$work = Join-Path (Get-Location).Path ('.tmp-gh-review-' + [guid]::NewGuid().ToString('N'))
$dir = (New-Item -ItemType Directory -Path $work).FullName
Write-Output "Research files: $dir"
$oldTemp = $env:TEMP
$oldTmp = $env:TMP
try {
$env:TEMP = $dir
$env:TMP = $dir
Read-ReviewSource 'apps/host/src/surface/long/matcher.rs' | Set-Content -LiteralPath "$dir/matcher.rs" -Encoding utf8NoBOM

# A1
$base='apps/host/src/surface'
$main=Read-ReviewSource "$base/long.rs"
$store=Read-ReviewSource "$base/long/store.rs"
$worker=Read-ReviewSource "$base/long/worker.rs"
if ($worker[139] -notmatch 'fn append_frame' -or $store[335] -notmatch 'fn pixels') { throw 'Source revision changed' }
$parts=@(
'#![allow(dead_code, unused_variables, unused_imports)]'
'#[path="matcher.rs"] mod matcher;'
$main[33..37]
$main[62..64]
'mod store { use super::*; use std::{collections::VecDeque,fs::File,io};'
$store[16..28]
'panic!("unexpected disk spill");'
$store[48..61]
'panic!("unexpected file read");'
$store[89..352]
'} }'
'mod worker { use super::*; use matcher::Frame; use std::time::Instant; use store::Roll; type Canvas=();'
$worker[39..50]
'}'
$worker[57..78]
$worker[132..234]
'}'
@'
fn make(axis: usize, offset: usize, horizontal: bool, range: std::ops::Range<usize>) -> Vec<u8> {
    let mut seed=350u32;
    let data:Vec<u8>=(0..450).map(|_|{
        seed=1664525u32.wrapping_mul(seed).wrapping_add(1013904223);
        (seed>>24) as u8
    }).collect();
    let (w,h)=if horizontal{(axis,240)}else{(240,axis)};
    let mut pixels=Vec::with_capacity(w*h*4);
    for y in 0..h {for x in 0..w {
        let pos=if horizontal {x}else{y};
        let v=if range.contains(&pos) {238} else {data[pos+offset]};
        pixels.extend([v,v,v,255]);
    }}
    pixels
}
fn compare_new_strip(horizontal:bool,backward:bool){
    let (w,h)=if horizontal{(360,240)}else{(240,360)};
    let (first,second,occlusion,shift)=if backward{(90,0,20..50,-90)}else{(0,90,310..340,90)};
    let a=make(360,first,horizontal,0..0);
    let expected=make(450,0,horizontal,0..0);
    for altered in [false,true] {
        let b=make(360,second,horizontal,if altered {occlusion.clone()} else {0..0});
        let mut job=Session::default();
        job.append_frame(w,h,&a,horizontal,Instant::now()).unwrap();
        let (pos,start,end,score)=job.previous.as_ref().unwrap().compare(&Frame::new(w,h,&b,horizontal)).unwrap();
        let Reply::Update{count,width,height,confidence,seam,status,..}=job.append_frame(w,h,&b,horizontal,Instant::now()).unwrap();
        let output=job.roll.pixels().unwrap();
        let changed=output.chunks_exact(4).zip(expected.chunks_exact(4)).filter(|(x,y)|x!=y).count();
        println!("horizontal={horizontal} dir={shift} covered={altered} match={pos} start={start} end={end} score={confidence} result={width}x{height} seam={seam:?} changed={changed} status={status}");
        assert_eq!(output.len(),expected.len());
        assert_eq!((pos,count,score),(shift,2,confidence));
        if !backward {assert_eq!(confidence,100);}
        assert!(changed==if altered {7200}else{0});
    }
}
#[test] fn down(){compare_new_strip(false,false)}
#[test] fn right(){compare_new_strip(true,false)}
#[test] fn up(){compare_new_strip(false,true)}
#[test] fn left(){compare_new_strip(true,true)}
}
'@
)
Invoke-ReviewFixture 'strip_probe' $parts

# A2
$audio=Read-ReviewSource 'apps/host/src/recording/audio.rs'
$recording=Read-ReviewSource 'apps/host/src/recording.rs'
$recover=Read-ReviewSource 'apps/host/src/recording/recovery.rs'
if ($recording[1512] -notmatch 'for .+ in audio_handles' -or $recover[104] -notmatch 'fn prepare_recoverable_wav') {throw 'Source revision changed'}
$body=@(
'#![allow(dead_code)]'
'use std::{fs::{self,File},io::{self,Read,Write,Seek,SeekFrom},path::{Path,PathBuf}};'
'mod audio { use super::*;'
$audio[39..64]
'}'
'mod recovery { use super::*; mod projects { pub fn unique_id(_: &[()])->u64{1} }'
$recover[101..180]
'}'
'fn partial(wav_path:&Path,bytes:usize)->Result<(),String>{'
'let name="test"; let format_bytes:[u8;16]=[1,0,1,0,128,187,0,0,0,119,1,0,2,0,16,0];'
$audio[145..155]
'file.write_all(&vec![0u8;bytes]).unwrap(); file.flush().unwrap(); Err("simulated stop after write".to_string()) }'
@'
#[test] fn partial_wav()->Result<(),String> {
  let dir=std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
  assert!(dir.file_name().unwrap().to_string_lossy().starts_with(".tmp-gh-review-"));
  let dir=dir.join(format!("synthetic-{}",std::process::id()));
  fs::create_dir(&dir).unwrap();
  for n in [96000usize,95999,0] {
    let case=dir.join(n.to_string());
    fs::create_dir(&case).unwrap();
    let fixture=case.join("fixture.wav");
    let first=case.join("mic.wav");
    let control=case.join("other.wav");
    assert!(partial(&fixture,n).is_err());
    assert!(partial(&first,n).is_err());
    let repair=recovery::prepare_recoverable_wav(&case,&fixture);
    assert_eq!(repair.is_some(),n>0);
    if let Some((path,true))=&repair {
       let copy=fs::read(path).unwrap();
       let orig=fs::read(&fixture).unwrap();
       assert_eq!(u32::from_le_bytes(copy[4..8].try_into().unwrap()) as usize,n+36);
       assert_eq!(u32::from_le_bytes(copy[40..44].try_into().unwrap()) as usize,n);
       assert_eq!(orig[4..8],[0;4]);
       assert_eq!(orig[40..44],[0;4]);
       assert_eq!(&orig[44..],&copy[44..]);
       fs::copy(path,&control).unwrap();
    }
    let mut failed_capture=0u8;
    let mut audio_handles=vec![(audio::Source::Microphone,100,first.clone(),std::thread::spawn(||Err::<(),_>("forced failure")))];
    if n>0 {audio_handles.push((audio::Source::System,100,control,std::thread::spawn(||Ok(()))))}
'@
$recording[1511..1521]
@'
    println!("payload={n} align={} repair_copy={} failed_wav_exists={} remaining={} failure_mask={failed_capture}",n%2==0,repair.is_some(),first.exists(),ready_tracks.len());
    assert_eq!(failed_capture,2);
    assert!(!first.exists());
    assert_eq!(ready_tracks.len(),usize::from(n>0));
  }
  Ok(())
}
'@
)
Invoke-ReviewFixture 'wav_probe' $body

# B5
$src=Read-ReviewSource 'apps/host/src/local_search.rs'
if ($src[939] -notmatch 'fn query_with_status') {throw 'Source revision changed'}
$parts=@(
'use std::{collections::VecDeque,sync::{OnceLock,Mutex,atomic::{AtomicUsize,Ordering::SeqCst}}};'
$src[36,88,93]
($src[195..253] -replace ', Serialize(, Deserialize)?','')
$src[313..324]
$src[398..399]
$src[408..413]
$src[793..802]
$src[855..905]
$src[937..1004]
@'
static CLIENT:AtomicUsize=AtomicUsize::new(41);
static FILE_COUNT:AtomicUsize=AtomicUsize::new(1);
static CALLS:AtomicUsize=AtomicUsize::new(0);
fn bundled_available()->bool{false}
fn bundled_resource()->Option<()>{None}
fn target_live(t:&TargetInfo)->bool{t.hwnd==CLIENT.load(SeqCst)}
fn resolve_target()->Option<TargetInfo>{
    Some(TargetInfo{hwnd:CLIENT.load(SeqCst),class_name:IPC_CLASS_PREFIX.into(),version:None,ipc_available:true,
        db_loaded:true,probe_total:20,probe_answered:true})
}
fn run_query_on(_: &TargetInfo,search:&str, _:u32,_:bool,_:&str)->Result<QueryResult,SearchError>{
    CALLS.fetch_add(1,SeqCst);
    let n=if search=="demo"{FILE_COUNT.load(SeqCst)}else{0};
    let items=(0..n).map(|i|SearchItem{name:format!("demo-{i}"),path:String::new(),extension:String::new(),size:1,
        modified_at:1,full_path:format!("demo-{i}"),is_folder:false,highlighted_name:String::new(),highlighted_path:String::new()}).collect();
    Ok(QueryResult{total:n as u32,items})
}
fn fetch(s:&str, n:u32){
    let spec=QuerySpec{search:s.into(),match_path:false,max_results:60,sort_mode:"name-asc".into()};
    let (result,reported)=query_with_status(spec).unwrap();
    println!("client={} corpus={} query={} total={} backend_calls={} live_reply={}",CLIENT.load(SeqCst),FILE_COUNT.load(SeqCst),s,result.total,CALLS.load(SeqCst),reported.is_some());
    assert_eq!(result.total,n);
}
#[test]
fn same_target(){
    fetch("demo",1);
    FILE_COUNT.store(2,SeqCst);
    assert!(status().ready());
    fetch("other",0);
    fetch("demo",1);
    assert_eq!(CALLS.load(SeqCst),2);
    CLIENT.store(42,SeqCst);
    assert!(status().ready());
    fetch("demo",2);
    FILE_COUNT.store(0,SeqCst);
    assert!(status().ready());
    fetch("demo",2);
    CLIENT.store(43,SeqCst);
    assert!(status().ready());
    fetch("demo",0);
}
'@
)
Invoke-ReviewFixture 'search_probe' $parts

# D1
$record=Read-ReviewSource 'apps/ui/src/clipboard/history/archive/records.rs'
if ($record[68] -notmatch 'fn letters') {throw 'Source revision changed'}
$body=@(
'mod clipboard { struct Record; impl Record {'
$record[68..79]
'}'
@'
fn pairs(s: &str)->[u64;16]{
    let mut mask=[0u64;16];
    let mut prev=None;
    for c in s.chars().flat_map(char::to_lowercase){
        let x=if c=='ς' {'σ'} else {c} as u64;
        if let Some(y)=prev{
            let pair:u64=(y<<21)|x;
            let bit=(pair.wrapping_mul(0x9e3779b97f4a7c15)>>54) as usize;
            mask[bit/64]|=1<<(bit%64);
        }
        prev=Some(x);
    }
    mask
}
fn fold(v:&[u64;16],words:usize)->[u64;16]{
    let mut out=[0u64;16];
    for (i,x) in v.iter().enumerate(){out[i%words]|=*x;}
    out
}
fn run(name:&str, samples:&[String],query:&str){
    let q=Record::letters(query);
    let qp=pairs(query);
    let mut counts=[0;6];
    for s in samples{
        let actual=s.contains(query);
        let old=(q&Record::letters(s))==q;
        assert!(!actual||old);
        counts[0]+=actual as usize;
        counts[1]+=old as usize;
        if old{
            let p=pairs(s);
            for (i,w) in [2,4,8,16].into_iter().enumerate(){
                let a=fold(&p,w);
                let b=fold(&qp,w);
                let keep=(0..w).all(|k|a[k]&b[k]==b[k]);
                assert!(!actual||keep);
                counts[2+i]+=keep as usize;
            }
        }
    }
    println!("sample={name} query={query} [matches,current,16B,32B,64B,128B]={counts:?}");
}
#[test]fn samples(){
    let n=5000;
    let sparse:Vec<_>=(0..n).map(|i|format!("{} {i} {}","存档文本".repeat(36),if i+1==n{"稀有目标"}else{"标有目稀"})).collect();
    for q in ["稀有目标","稀有稀有","稀","文本"]{run("sparse",&sparse,q);}
    let mut seed=350u32;
    for len in [160,512,2048] {
        let mut corpus=Vec::new();
        for i in 0..n{
            let mut row=String::new();
            for _ in 0..len{
                seed=1664525u32.wrapping_mul(seed).wrapping_add(1013904223);
                row.push(char::from_u32(0x4e00+(seed>>21)).unwrap());
            }
            if i%500==499{row.push_str("稀有目标");}
            corpus.push(row);
        }
        for q in ["稀有目标","稀有"]{run(&format!("varied{len}"),&corpus,q);}
    }
    let distributed:Vec<_>=(0..n).map(|i|format!("{} {i} {}","存档文本".repeat(36),if i+1==n{"稀有目标"}else{"稀有/有目/目标"})).collect();
    run("distributed",&distributed,"稀有目标");
}
}
'@
)
Invoke-ReviewFixture 'filter_probe' $body
} finally {
    $env:TEMP = $oldTemp
    $env:TMP = $oldTmp
}
}
```

</details>
