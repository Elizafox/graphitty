//! Query framing, terminal responses and preservation of host input.

use graphitty::{CellMetrics, Probe, ProbeReport, Support};

fn probe() -> Probe {
    Probe::new(31.try_into().unwrap())
}

#[test]
fn queries_use_the_reserved_id() {
    assert_eq!(
        Probe::new(u32::MAX.try_into().unwrap()).queries(),
        b"\x1b_Gi=4294967295,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[16t\x1b[c"
    );
}

#[test]
fn background_query_and_reply_matching_are_opt_in() {
    assert_eq!(
        probe().with_background_query().queries(),
        b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[16t\x1b]11;?\x1b\\\x1b[c"
    );
    let mut p = probe();
    let mut input = Vec::new();
    let reply = b"\x1b]11;rgb:1111/2222/3333\x1b\\";
    p.feed(reply, &mut input);
    assert_eq!(input, reply);
    assert_eq!(p.finish(&mut input).background, None);
}

#[test]
fn background_replies_at_every_split() {
    for (reply, expected) in [
        ("\x1b]11;rgb:1e1e/1e1e/2E2E\x1b\\", [30, 30, 46]),
        ("\x1b]11;rgb:00/7F/ff\x07", [0, 127, 255]),
        ("\x1b]11;rgb:a/800/fF\x1b\\", [170, 128, 255]),
        ("\x1b]11;rgb:00ff/ff00/ffff\x07", [1, 254, 255]),
    ] {
        let bytes = format!("x\x1b[6;20;9t{reply}\x1b[?62;4c\x1b_Gi=31;OK\x1b\\y");
        for split in 0..=bytes.len() {
            let (first, second) = bytes.as_bytes().split_at(split);
            let mut p = probe().with_background_query();
            let mut input = Vec::new();
            p.feed(first, &mut input);
            p.feed(second, &mut input);
            let report = p.report();
            assert_eq!(
                report.background,
                Some(expected),
                "{reply:?} split at {split}"
            );
            assert_eq!(report.kitty, Support::Supported);
            assert_eq!(report.sixel, Support::Supported);
            assert_eq!(
                report.cell_metrics,
                Some(CellMetrics {
                    width: 9,
                    height: 20
                })
            );
            assert_eq!(p.finish(&mut input), report);
            assert_eq!(input, b"xy");
        }
    }
}

#[test]
fn background_probe_preserves_paste_other_osc_and_duplicates() {
    let mut p = probe().with_background_query();
    let mut input = Vec::new();
    let unrelated =
        b"\x1b]10;rgb:0/0/0\x07\x1b]0;title\x1b\\\x1b[200~\x1b]11;rgb:f/f/f\x1b\\\x1b[201~";
    let reply = b"\x1b]11;rgb:00/00/00\x07";
    let duplicate = b"\x1b]11;rgb:12/34/56\x1b\\";
    for byte in unrelated.iter().chain(reply).chain(duplicate) {
        p.feed(std::slice::from_ref(byte), &mut input);
    }
    assert_eq!(p.finish(&mut input).background, Some([0; 3]));
    assert_eq!(input, [unrelated.as_slice(), duplicate].concat());
}

#[test]
fn malformed_background_replies_leave_the_query_open() {
    let mut p = probe().with_background_query();
    let mut input = Vec::new();
    let mut noise = Vec::new();
    for fields in [
        "",
        "a/b",
        "0//0",
        "1/2/3/4",
        "00000/0/0",
        "+1/0/0",
        "a/b/zz",
        "0/0/0 ",
    ] {
        noise.extend_from_slice(format!("\x1b]11;rgb:{fields}\x1b\\").as_bytes());
    }
    noise.extend(b"\x1b]11;rgb:");
    noise.extend([b'a'; 8192]);
    noise.extend(b"\x1b]11;rgb:1/2/3");
    p.feed(&noise, &mut input);
    assert!(input.len() >= 8192, "oversized OSC must be released");
    assert_eq!(p.report().background, None);
    p.feed(b"\x1b]11;rgb:11/22/33\x07", &mut input);
    assert_eq!(p.finish(&mut input).background, Some([17, 34, 51]));
    assert_eq!(input, noise);
}

#[test]
fn terminal_replies_at_every_split() {
    use Support::{Supported, Unknown, Unsupported};
    let cases: &[(&[u8], _, _, _, _)] = &[
        (
            b"\x1b_Gi=31;OK\x1b\\\x1b[6;20;9t\x1b[?62;52;c",
            Supported,
            Unsupported,
            9,
            20,
        ),
        (
            b"\x1b_Gi=31;OK\x1b\\\x1b[6;18;8t\x1b[?62;1;4c",
            Supported,
            Supported,
            8,
            18,
        ),
        (
            b"\x1b[6;13;6t\x1b[?63;1;2;4;6;9;15;17;22;28c",
            Unknown,
            Supported,
            6,
            13,
        ),
    ];
    for &(bytes, kitty, sixel, width, height) in cases {
        for split in 0..=bytes.len() {
            let (first, second) = bytes.split_at(split);
            let mut p = probe();
            let mut input = Vec::new();
            p.feed(first, &mut input);
            p.feed(second, &mut input);
            let report = ProbeReport {
                kitty,
                sixel,
                cell_metrics: Some(CellMetrics { width, height }),
                background: None,
            };
            assert_eq!(p.report(), report);
            assert_eq!(p.finish(&mut input), report);
            assert_eq!(input, b"");
        }
    }
}

#[test]
fn windows_terminal_advertises_sixel_at_level_61() {
    let mut p = probe();
    let mut input = Vec::new();
    p.feed(b"\x1b[?61;4;6;7;14;21;22;23;24;28;32;42;52c", &mut input);
    assert_eq!(
        p.finish(&mut input),
        ProbeReport {
            sixel: Support::Supported,
            ..ProbeReport::default()
        }
    );
    assert_eq!(input, b"");
}

#[test]
fn bytewise_input_keeps_paste_keys_and_other_clients_replies() {
    let mut p = probe();
    let mut input = vec![0xff];
    let unrelated =
        b"a\x1b[A\xc3\xa9\x1b[200~\x1b[?62;4c\x1b_Gi=31;OK\x1b\\\x1b[201~\x1b_Gi=32;OK\x1b\\";
    let replies = b"\x1b[?62;14c\x1b_Gi=31;ENOTSUP:format unavailable\x1b\\";
    let duplicate = b"\x1b[?62;4c\x1b_Gi=31;OK\x1b\\";
    for byte in unrelated.iter().chain(replies).chain(duplicate) {
        p.feed(std::slice::from_ref(byte), &mut input);
    }
    let report = p.finish(&mut input);
    assert_eq!(report.sixel, Support::Unsupported);
    assert_eq!(report.kitty, Support::Unsupported);
    assert_eq!(input, [&[0xff][..], unrelated, duplicate].concat());
}

#[test]
fn timeout_returns_every_unfinished_prefix() {
    for bytes in [
        b"\x1b_Gi=31;OK\x1b\\".as_slice(),
        b"\x1b[6;20;9t",
        b"\x1b[?62;4c",
        b"\x1b]11;rgb:0000/1111/2222\x1b\\",
        b"\x1b]11;rgb:00/11/22\x07",
    ] {
        for len in 0..bytes.len() {
            let prefix = bytes.split_at(len).0;
            for mut p in [probe(), probe().with_background_query()] {
                let mut input = Vec::new();
                p.feed(prefix, &mut input);
                assert_eq!(p.finish(&mut input), ProbeReport::default());
                assert_eq!(input, prefix);
            }
        }
    }
}

#[test]
fn malformed_and_oversized_sequences_recover() {
    let mut p = probe();
    let mut input = Vec::new();
    let mut noise = b"\x1b[6;0;8t\x1b[6;18;9999999999999999999999999t\x1b[?62;4;;1c\x1b[?1;4c\x1b_Gi=31;broken\x1b\\\x1b_G".to_vec();
    noise.extend([b'x'; 8192]);
    noise.extend(b"\x1b_Gi=31;OK\x1b");
    p.feed(&noise, &mut input);
    assert!(input.len() >= 8192, "oversized input must be released");
    assert_eq!(p.report(), ProbeReport::default());
    p.feed(b"\x1b[6;12;7t", &mut input);
    assert_eq!(
        p.finish(&mut input).cell_metrics,
        Some(CellMetrics {
            width: 7,
            height: 12
        })
    );
    assert_eq!(input, noise);
}

#[test]
fn inconclusive_replies_are_consumed_once() {
    let mut p = probe();
    let mut input = Vec::new();
    let replies = b"\x1b[?6c\x1b_Gi=31;ENOMEM:out of memory\x1b\\";
    p.feed(replies, &mut input);
    assert_eq!(input, b"");
    p.feed(replies, &mut input);
    assert_eq!(p.finish(&mut input), ProbeReport::default());
    assert_eq!(input, replies);
}
