use std::cmp::Ordering;

/// Missing starts compare equal to any instant of the same priority, so a
/// comparison involving one uses the original position. These comparisons
/// can form cycles. They must never be passed to a sort requiring a total order.
#[derive(Clone, Copy)]
pub(super) struct Rank<T> {
    pub status: u8,
    pub instant: Option<T>,
    pub index: usize,
}

impl<T: Ord + Copy> Rank<T> {
    fn before(self, other: Self) -> bool {
        self.status
            .cmp(&other.status)
            .then_with(|| match (self.instant, other.instant) {
                (Some(a), Some(b)) => a.cmp(&b),
                _ => Ordering::Equal,
            })
            .then(self.index.cmp(&other.index))
            .is_lt()
    }
}

// Preserve the mobile median and scan sequence when comparisons can form cycles.
fn partition<T: Ord + Copy>(rows: &mut [Rank<T>]) -> usize {
    let last = rows.len() - 1;
    rows.swap(1, last / 2);
    for (a, b) in [(1, last), (0, 1), (1, last)] {
        if rows[b].before(rows[a]) {
            rows.swap(a, b);
        }
    }
    let pivot = rows[1];
    let (mut low, mut high) = (2, last);
    while low <= high {
        if rows[low].before(pivot) {
            low += 1;
        } else if pivot.before(rows[high]) {
            high -= 1;
        } else {
            rows.swap(low, high);
            low += 1;
            high -= 1;
        }
    }
    rows.swap(1, high);
    high
}

fn sift<T: Ord + Copy>(rows: &mut [Rank<T>], mut parent: usize) {
    while parent < rows.len() / 2 {
        let left = 2 * parent + 1;
        let right = left + 1;
        let child = if right < rows.len() && rows[left].before(rows[right]) {
            right
        } else {
            left
        };
        if !rows[parent].before(rows[child]) {
            break;
        }
        rows.swap(parent, child);
        parent = child;
    }
}

fn heap_sort<T: Ord + Copy>(rows: &mut [Rank<T>]) {
    for parent in (0..rows.len() / 2).rev() {
        sift(rows, parent);
    }
    for end in (1..rows.len()).rev() {
        rows.swap(0, end);
        sift(&mut rows[..end], 0);
    }
}

// Only the left partition contributes to the upcoming appointment. The expense
// list needs both partitions, including entries without a usable date.
fn order<T: Ord + Copy>(mut rows: &mut [Rank<T>], mut budget: u32, full: bool) {
    while rows.len() > 6 {
        if budget == 0 {
            return heap_sort(rows);
        }
        let pivot = partition(rows);
        budget -= 1;
        if full {
            order(&mut rows[pivot + 1..], budget, true);
        }
        rows = &mut rows[..pivot];
    }
    for i in 1..rows.len() {
        for j in (1..=i).rev() {
            if !rows[j].before(rows[j - 1]) {
                break;
            }
            rows.swap(j - 1, j);
        }
    }
}

pub(super) fn first_index<T: Ord + Copy>(rows: &mut [Rank<T>]) -> usize {
    order(rows, 2 * rows.len().ilog2(), false);
    rows[0].index
}

pub(super) fn sort<T: Ord + Copy>(rows: &mut [Rank<T>]) {
    order(
        rows,
        2 * rows.len().checked_ilog2().unwrap_or_default(),
        true,
    );
}
