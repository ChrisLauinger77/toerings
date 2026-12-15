use super::Times;
use crate::data_harvester::cpu::{parse_ticks, Point};
use std::io::{self, BufRead};

fn point<'a>(fields: impl Iterator<Item = &'a str>) -> crate::error::Result<Point> {
    let (idle, work) = parse_ticks(fields)?;
    Ok((work, work + idle))
}

pub(super) fn read_times() -> crate::error::Result<Times> {
    parse(io::BufReader::new(std::fs::File::open("/proc/stat")?))
}

fn parse(reader: impl BufRead) -> crate::error::Result<Times> {
    let mut cores = Vec::new();
    let mut aggregate = None;
    for line in reader.lines() {
        let line = line?;
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("cpu") => {
                aggregate = point(fields).ok();
            }
            Some(label)
                if label
                    .strip_prefix("cpu")
                    .is_some_and(|id| id.parse::<usize>().is_ok()) =>
            {
                cores.push(point(fields).ok())
            }
            _ => break,
        }
    }
    if cores.iter().all(Option::is_none) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Missing CPU counters").into());
    }
    Ok(Times {
        cores,
        average: aggregate,
    })
}

#[test]
fn counts_steal_once_and_keeps_missing_core_positions() {
    let input = b"cpu 1 2 3 4 5 6 7 8 9 10\ncpu0 bad\ncpu2 1 2 3 4\nintr 12\n";
    let times = parse(&input[..]).unwrap();
    assert_eq!(times.average, Some((27., 36.)));
    assert_eq!(times.cores, [None, Some((6., 10.))]);
    assert!(parse(&b"cpu0 bad"[..]).is_err());
}

#[test]
fn broken_or_missing_aggregate_preserves_core_readings() {
    for header in ["cpu invalid\n", "cpu 1 2\n", ""] {
        let input = format!("{header}cpu0 1 2 3 4\ncpu1 4 5 6 7\n");
        let times = parse(input.as_bytes()).unwrap();
        assert_eq!(times.average, None);
        assert_eq!(times.cores, [Some((6., 10.)), Some((15., 22.))]);
    }
}
