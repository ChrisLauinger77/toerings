use super::{CpuData, CpuDataType, CpuHarvest, Point};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::read_times;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::read_times;

struct Times {
    cores: Vec<Option<Point>>,
    average: Option<Point>,
}

pub async fn get_cpu_data_list(
    show_average_cpu: bool,
    previous_cpu_times: &mut Vec<Point>,
    previous_average_cpu_time: &mut Option<Point>,
) -> crate::error::Result<CpuHarvest> {
    sample(
        show_average_cpu,
        previous_cpu_times,
        previous_average_cpu_time,
        |average| Ok(read_times(average)?),
    )
    .await
}

async fn sample(
    show_average_cpu: bool,
    previous_cpu_times: &mut Vec<Point>,
    previous_average_cpu_time: &mut Option<Point>,
    mut read: impl FnMut(bool) -> crate::error::Result<Times>,
) -> crate::error::Result<CpuHarvest> {
    if !show_average_cpu {
        *previous_average_cpu_time = None;
    }
    let mut current = read(show_average_cpu)?;
    let cold_cores = previous_cpu_times.is_empty();
    let cold_average = show_average_cpu && previous_average_cpu_time.is_none();
    if cold_cores || cold_average {
        // Enabling the average must not shorten the existing per-core interval.
        let baseline = current;
        futures_timer::Delay::new(std::time::Duration::from_millis(100)).await;
        current = read(show_average_cpu)?;
        if cold_cores {
            update_cpu_history(&baseline.cores, previous_cpu_times);
        }
        if cold_average {
            *previous_average_cpu_time = baseline.average;
        }
    }

    let mut result = Vec::with_capacity(current.cores.len() + usize::from(show_average_cpu));
    if let Some(now) = current.average {
        result.push(CpuData {
            data_type: CpuDataType::Avg,
            cpu_usage: usage(previous_average_cpu_time.replace(now), now),
        });
    }
    for (index, cpu_usage) in update_cpu_history(&current.cores, previous_cpu_times)
        .into_iter()
        .enumerate()
    {
        result.push(CpuData {
            data_type: CpuDataType::Cpu(index),
            cpu_usage,
        });
    }
    Ok(result)
}

fn usage(past: Option<Point>, now: Point) -> f64 {
    match past {
        Some(past) if now.0 >= past.0 && now.1 > past.1 => {
            (((now.0 - past.0) / (now.1 - past.1)) * 100.0).clamp(0.0, 100.0)
        }
        _ => 0.0,
    }
}

// Topology changes invalidate positional baselines. In particular, never zip a
// newly expanded CPU list against a permanently shortened history vector.
fn update_cpu_history(current: &[Option<Point>], previous: &mut Vec<Point>) -> Vec<f64> {
    let topology_changed = current.len() != previous.len();
    let mut next = Vec::with_capacity(current.len());
    let usage = current
        .iter()
        .enumerate()
        .map(|(index, current)| {
            let past = if topology_changed {
                None
            } else {
                previous.get(index).copied()
            };
            let Some(now) = current else {
                next.push(past.unwrap_or((f64::NAN, f64::NAN)));
                return 0.0;
            };
            next.push(*now);
            usage(past, *now)
        })
        .collect();
    *previous = next;
    usage
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enabling_average_warms_it_without_resetting_core_history() {
        let mut cores = vec![(0., 0.)];
        let mut average = Some((1., 10.));
        futures::executor::block_on(async {
            sample(false, &mut cores, &mut average, |_| {
                Ok(Times {
                    cores: vec![Some((10., 100.))],
                    average: None,
                })
            })
            .await
            .unwrap();
            assert!(average.is_none());
            let mut snapshots = [(20., 200.), (70., 300.)].into_iter();
            let result = sample(true, &mut cores, &mut average, |enabled| {
                assert!(enabled);
                let point = snapshots.next().unwrap();
                Ok(Times {
                    cores: vec![Some(point)],
                    average: Some(point),
                })
            })
            .await
            .unwrap();
            assert_eq!(result[0].cpu_usage, 50.);
            assert_eq!(result[1].cpu_usage, 30.);
        });
    }

    #[test]
    fn grows_again_after_cpu_removal_and_rebaselines() {
        let mut previous = vec![(10.0, 100.0); 4];
        assert_eq!(
            update_cpu_history(&[Some((20.0, 200.0)); 2], &mut previous),
            vec![0.0; 2]
        );
        assert_eq!(
            update_cpu_history(&[Some((30.0, 300.0)); 4], &mut previous),
            vec![0.0; 4]
        );
        assert_eq!(
            update_cpu_history(&[Some((80.0, 400.0)); 4], &mut previous),
            vec![50.0; 4]
        );
    }
    #[test]
    fn missing_cpu_reading_keeps_the_last_valid_counter() {
        let mut previous = vec![(10.0, 100.0)];
        assert_eq!(update_cpu_history(&[None], &mut previous), vec![0.0]);
        assert_eq!(
            update_cpu_history(&[Some((110.0, 300.0))], &mut previous),
            vec![50.0]
        );
        assert_eq!(
            update_cpu_history(&[Some((1.0, 5.0))], &mut previous),
            vec![0.0]
        );
    }
}
