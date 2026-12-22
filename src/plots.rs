/// A farm's plots in order: the work item number of each crop, `None` for an empty plot.
pub type Plots = Vec<Option<i64>>;

pub fn settle(plots: &[Option<i64>], in_progress: &[i64]) -> Plots {
    let mut settled: Plots = plots
        .iter()
        .map(|plot| plot.filter(|n| in_progress.contains(n)))
        .collect();
    let mut newcomers: Vec<i64> = in_progress
        .iter()
        .copied()
        .filter(|n| !settled.contains(&Some(*n)))
        .collect();
    newcomers.sort_unstable();
    for number in newcomers {
        match settled.iter().position(Option::is_none) {
            Some(empty) => settled[empty] = Some(number),
            None => settled.push(Some(number)),
        }
    }
    let last_crop = settled.iter().rposition(Option::is_some).unwrap_or(0);
    settled.resize(last_crop + 1, None);
    settled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_poll_places_crops_in_order_of_number() {
        assert_eq!(settle(&[None], &[9, 3, 5]), [Some(3), Some(5), Some(9)]);
    }

    #[test]
    fn a_farm_with_no_crops_keeps_one_empty_plot() {
        assert_eq!(settle(&[None], &[]), [None]);
        assert_eq!(settle(&[Some(3), Some(5)], &[]), [None]);
    }

    #[test]
    fn a_new_crop_takes_the_first_empty_plot_before_a_new_one() {
        assert_eq!(
            settle(&[Some(7), None, Some(8)], &[1, 2, 7, 8]),
            [Some(7), Some(1), Some(8), Some(2)]
        );
    }

    #[test]
    fn an_emptied_plot_between_crops_stays_and_nothing_moves() {
        assert_eq!(
            settle(&[Some(1), Some(2), Some(3)], &[1, 3]),
            [Some(1), None, Some(3)]
        );
    }

    #[test]
    fn emptying_the_last_plot_destroys_it_and_the_empty_ones_before_it() {
        assert_eq!(settle(&[Some(1), None, None, Some(4)], &[1]), [Some(1)]);
    }

    #[test]
    fn a_plot_emptied_by_a_poll_is_reused_by_a_crop_of_the_same_poll() {
        assert_eq!(settle(&[Some(1), Some(2)], &[2, 3]), [Some(3), Some(2)]);
    }
}
