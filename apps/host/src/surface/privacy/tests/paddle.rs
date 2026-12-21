//! End-to-end fixture. Run the test executable beside the verified OCR
//! worker and model bundle. No application windows or desktop capture.
use super::*;
use crate::local_ocr::{Backend, Options};

const ROWS: &[&[&str]] = &[
    &["联系电话：", "13800000000", "（工作日）"],
    &["身份证号：", "11010519491231002X", "  已核验"],
    &["API Key: ", "sk-test-Abc123456789", "  /  sandbox"],
    &["联系邮箱：", "demo@example.test", "  接收通知"],
    &["银行卡号：", "4111 1111 1111 1111", "  储蓄卡"],
    &["服务器地址：", "192.0.2.18", "  连接正常"],
    &["订单状态：已完成，感谢使用"],
];

const PAIRS: &[&[&str]] = &[
    &[
        "手机：",
        "13800000000",
        "  邮箱：",
        "demo@example.test",
        "  仅内部",
    ],
    &[
        "主号：",
        "13800000000",
        "  备用号：",
        "13900000000",
        "  已核验",
    ],
    &["电话 ", "13800000000", " 请勿外传"],
    &["电话", "13800000000", "已绑定"],
];

type Fields = Vec<Vec<std::ops::Range<i32>>>;

// Alternate labels and private values. Glyph extents come from GDI at
// drawing time and are never passed to the OCR or localization code.
fn draw(size: i32, dark: bool, rows: &[&[&str]], width: i32) -> (Canvas, Fields) {
    let w = size * width;
    let h = size * (rows.len() as i32 * 2 + 1);
    let mut c = Canvas::allocate_dib(
        Area {
            w: w + 55,
            h: h + 44,
            ..Area::default()
        },
        BitmapSource::Fill(255),
    )
    .unwrap();
    c.selection = Area { x: 23, y: 17, w, h };
    c.editing = true;
    let mut edges = vec![];
    unsafe {
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            ANTIALIASED_QUALITY.into(),
            0,
            w!("Microsoft YaHei UI"),
        );
        assert!(!font.is_null());
        let old = SelectObject(c.dc, font);
        if dark {
            SetDCBrushColor(c.dc, 0x392b21);
            FillRect(
                c.dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: c.screen.w,
                    bottom: c.screen.h,
                },
                GetStockObject(DC_BRUSH),
            );
        }
        SetBkMode(c.dc, TRANSPARENT as _);
        SetTextColor(c.dc, if dark { 0xfff6f2 } else { 0x473325 });
        for (i, row) in rows.iter().enumerate() {
            let mut x = size;
            let y = size * (2 * i as i32 + 1) - size / 8;
            let mut fields = Vec::new();
            for (j, s) in row.iter().enumerate() {
                let text = wide(s);
                let mut extent = SIZE::default();
                let n = text.len() as i32 - 1;
                assert_ne!(
                    GetTextExtentPoint32W(c.dc, text.as_ptr(), n, &mut extent),
                    0
                );
                assert_ne!(
                    TextOutW(c.dc, c.selection.x + x, c.selection.y + y, text.as_ptr(), n),
                    0
                );
                if j % 2 == 1 {
                    fields.push(x..x + extent.cx);
                }
                x += extent.cx;
            }
            assert!(x < w);
            edges.push(fields);
        }
        SelectObject(c.dc, old);
        DeleteObject(font);
    }
    (c, edges)
}

#[test]
#[ignore = "requires the packaged Paddle worker and verified PP-OCRv4 resources"]
fn paddle_inline_values() {
    for (size, dark, rows, width) in [
        (24, false, ROWS, 27),
        (18, true, ROWS, 27),
        (16, false, ROWS, 27),
        (32, false, ROWS, 27),
        (24, false, PAIRS, 35),
    ] {
        let (mut c, edges) = draw(size, dark, rows, width);
        let frame = Snapshot::render(&c).unwrap();
        let (w, h, data) = frame.frame();
        let cancel = AtomicBool::new(false);
        let image = Image::bgra(w, h, data, true, [0, 0, w, h], &cancel).unwrap();
        let rules = PrivacyRules {
            ipv4: true,
            bank_card: true,
            ..Default::default()
        };
        let boxes = image
            .privacy_regions_with(&cancel, rules, Options::default(), &[Backend::Paddle])
            .expect("Paddle recognition failed. No Windows fallback for this test.");
        assert_eq!(
            boxes.len(),
            edges.iter().map(Vec::len).sum::<usize>(),
            "one mask per value at {size}px"
        );
        let scan = job(&c);
        apply(&mut c, &scan, Ok(boxes)).unwrap();
        let out = Snapshot::finished(&c).unwrap();
        let after = out.frame().2;

        for (i, fields) in edges.into_iter().enumerate() {
            let mut private_ink = 0;
            let mut ordinary_ink = 0;
            for y in size * (2 * i as i32 + 1) - size / 4..size * (2 * i as i32 + 2) + size / 2 {
                for x in 0..w as i32 {
                    let off = (((h as i32 - 1 - y) * w as i32 + x) * 4) as usize;
                    // Exclude faint edge blending. The mask colour may match
                    // a channel of a glyph, so compare all three together.
                    let ink = if dark {
                        data[off + 1] > 128
                    } else {
                        data[off + 1] < 170
                    };
                    if ink {
                        let changed = data[off..off + 3] != after[off..off + 3];
                        let sensitive = fields.iter().any(|r| r.contains(&x));
                        assert_eq!(changed, sensitive, "{size}px row {i}, x={x} y={y}");
                        if sensitive {
                            private_ink += 1;
                        } else {
                            ordinary_ink += 1;
                        }
                    }
                }
            }
            assert!(fields.is_empty() || private_ink > 100);
            assert!(ordinary_ink > 50);
        }
    }
}
