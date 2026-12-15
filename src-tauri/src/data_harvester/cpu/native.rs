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
        || Ok(read_times()?),
    )
    .await
}

async fn sample(
    show_average_cpu: bool,
    previous_cpu_times: &mut Vec<Point>,
    previous_average_cpu_time: &mut Option<Point>,
    mut read: impl FnMut() -> crate::error::Result<Times>,
) -> crate::error::Result<CpuHarvest> {
    let mut current = read()?;
    if previous_cpu_times.is_empty() {
        let baseline = current;
        futures_timer::Delay::new(std::time::Duration::from_millis(100)).await;
        current = read()?;
        update_cpu_history(&baseline.cores, previous_cpu_times);
        *previous_average_cpu_time = baseline.average;
    }

    // Keep the average on the same interval as the cores even while hidden.
    // Darwin sums the currently online cores. Linux supplies an independent total.
    #[cfg(target_os = "macos")]
    if previous_cpu_times.len() != current.cores.len() {
        *previous_average_cpu_time = None;
    }
    let past = std::mem::replace(previous_average_cpu_time, current.average);
    let mut result = Vec::with_capacity(current.cores.len() + usize::from(show_average_cpu));
    if show_average_cpu {
        result.push(CpuData {
            data_type: CpuDataType::Avg,
            // Keep the first slot stable, as for a missing per-core counter.
            cpu_usage: current.average.map_or(0.0, |average| usage(past, average)),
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
    fn enabling_average_uses_the_same_interval_without_an_extra_read() {
        let mut cores = vec![(0., 0.)];
        let mut average = None;
        let mut snapshots = [(10., 100.), (70., 300.)].into_iter();
        let mut read = || {
            let point = snapshots.next().expect("only one read per sample");
            Ok(Times {
                cores: vec![Some(point)],
                average: Some(point),
            })
        };
        futures::executor::block_on(async {
            let hidden = sample(false, &mut cores, &mut average, &mut read)
                .await
                .unwrap();
            assert_eq!(hidden.len(), 1);
            assert_eq!(average, Some((10., 100.)));
            let result = sample(true, &mut cores, &mut average, read).await.unwrap();
            assert_eq!(result[0].cpu_usage, 30.);
            assert_eq!(result[1].cpu_usage, 30.);
        });
    }

    #[test]
    fn missing_average_keeps_the_first_slot_and_valid_core_usage() {
        let mut cores = vec![(10., 100.), (20., 100.)];
        let mut average = Some((30., 200.));
        let result = futures::executor::block_on(sample(true, &mut cores, &mut average, || {
            Ok(Times {
                cores: vec![Some((40., 200.)), Some((70., 200.))],
                average: None,
            })
        }))
        .unwrap();
        assert_eq!(result.len(), 3);
        assert!(matches!(result[0].data_type, CpuDataType::Avg));
        assert!(matches!(result[1].data_type, CpuDataType::Cpu(0)));
        assert!(matches!(result[2].data_type, CpuDataType::Cpu(1)));
        assert_eq!(
            result.iter().map(|cpu| cpu.cpu_usage).collect::<Vec<_>>(),
            [0., 30., 50.]
        );
    }

    #[test]
    fn core_count_changes_only_reset_an_average_derived_from_cores() {
        let mut cores = vec![(10., 100.)];
        let mut average = Some((10., 100.));
        for count in [2, 1] {
            let (work, total) = average.unwrap();
            let result =
                futures::executor::block_on(sample(true, &mut cores, &mut average, || {
                    Ok(Times {
                        cores: vec![Some((20., 200.)); count],
                        average: Some((work + 80., total + 100.)),
                    })
                }))
                .unwrap();
            assert_eq!(
                result[0].cpu_usage,
                if cfg!(target_os = "macos") { 0. } else { 80. }
            );
            assert_eq!(average, Some((work + 80., total + 100.)));
            assert!(result[1..].iter().all(|cpu| cpu.cpu_usage == 0.));
        }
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
