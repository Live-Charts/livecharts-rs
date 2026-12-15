//! .NET's List<T>.Sort(Comparison<T>) (ArraySortHelper<T>.IntrospectiveSort): an unstable sort whose order for
//! equal keys LiveCharts' layouts depend on (the treemap's tiles of equal weight, the sankey columns' nodes at the
//! same height): insertion sort up to 16 items (2 and 3 items: compare-and-swap networks), then quicksort with a
//! median-of-three pivot, falling back to heapsort past the depth limit.

use std::cmp::Ordering;

const INTROSORT_SIZE_THRESHOLD: usize = 16;

/// Sorts `keys` as List<T>.Sort(comparison) does.
pub fn sort<T: Copy>(keys: &mut [T], cmp: impl Fn(&T, &T) -> Ordering) {
    if keys.len() > 1 {
        // 2 * (BitOperations.Log2((uint)length) + 1)
        let depth = 2 * ((usize::BITS - 1 - keys.len().leading_zeros()) as usize + 1);
        intro_sort(keys, depth, &cmp);
    }
}

/// IComparable<double>.CompareTo / IComparable<float>.CompareTo: NaN sorts before every number.
pub fn compare_f64(a: f64, b: f64) -> Ordering {
    if a < b {
        Ordering::Less
    } else if a > b {
        Ordering::Greater
    } else if a == b {
        Ordering::Equal
    } else if a.is_nan() {
        if b.is_nan() {
            Ordering::Equal
        } else {
            Ordering::Less
        }
    } else {
        Ordering::Greater
    }
}

fn intro_sort<T: Copy>(keys: &mut [T], mut depth_limit: usize, cmp: &impl Fn(&T, &T) -> Ordering) {
    let mut partition_size = keys.len();
    while partition_size > 1 {
        if partition_size <= INTROSORT_SIZE_THRESHOLD {
            if partition_size == 2 {
                swap_if_greater(keys, cmp, 0, 1);
                return;
            }
            if partition_size == 3 {
                swap_if_greater(keys, cmp, 0, 1);
                swap_if_greater(keys, cmp, 0, 2);
                swap_if_greater(keys, cmp, 1, 2);
                return;
            }
            insertion_sort(&mut keys[..partition_size], cmp);
            return;
        }
        if depth_limit == 0 {
            heap_sort(&mut keys[..partition_size], cmp);
            return;
        }
        depth_limit -= 1;
        let p = pick_pivot_and_partition(&mut keys[..partition_size], cmp);
        intro_sort(&mut keys[p + 1..partition_size], depth_limit, cmp);
        partition_size = p;
    }
}

fn swap_if_greater<T: Copy>(keys: &mut [T], cmp: &impl Fn(&T, &T) -> Ordering, i: usize, j: usize) {
    if cmp(&keys[i], &keys[j]) == Ordering::Greater {
        keys.swap(i, j);
    }
}

fn pick_pivot_and_partition<T: Copy>(keys: &mut [T], cmp: &impl Fn(&T, &T) -> Ordering) -> usize {
    let hi = keys.len() - 1;
    let middle = hi >> 1;
    swap_if_greater(keys, cmp, 0, middle);
    swap_if_greater(keys, cmp, 0, hi);
    swap_if_greater(keys, cmp, middle, hi);
    let pivot = keys[middle];
    keys.swap(middle, hi - 1);
    let (mut left, mut right) = (0usize, hi - 1);
    while left < right {
        // while (left < (hi - 1) && comparer(keys[++left], pivot) < 0) ;
        while left < hi - 1 {
            left += 1;
            if cmp(&keys[left], &pivot) != Ordering::Less {
                break;
            }
        }
        // while (right > 0 && comparer(pivot, keys[--right]) < 0) ;
        while right > 0 {
            right -= 1;
            if cmp(&pivot, &keys[right]) != Ordering::Less {
                break;
            }
        }
        if left >= right {
            break;
        }
        keys.swap(left, right);
    }
    if left != hi - 1 {
        keys.swap(left, hi - 1);
    }
    left
}

fn heap_sort<T: Copy>(keys: &mut [T], cmp: &impl Fn(&T, &T) -> Ordering) {
    let n = keys.len();
    let mut i = n >> 1;
    while i >= 1 {
        down_heap(keys, i, n, cmp);
        i -= 1;
    }
    let mut i = n;
    while i > 1 {
        keys.swap(0, i - 1);
        down_heap(keys, 1, i - 1, cmp);
        i -= 1;
    }
}

fn down_heap<T: Copy>(keys: &mut [T], mut i: usize, n: usize, cmp: &impl Fn(&T, &T) -> Ordering) {
    let d = keys[i - 1];
    while i <= n >> 1 {
        let mut child = 2 * i;
        if child < n && cmp(&keys[child - 1], &keys[child]) == Ordering::Less {
            child += 1;
        }
        if cmp(&d, &keys[child - 1]) != Ordering::Less {
            break;
        }
        keys[i - 1] = keys[child - 1];
        i = child;
    }
    keys[i - 1] = d;
}

fn insertion_sort<T: Copy>(keys: &mut [T], cmp: &impl Fn(&T, &T) -> Ordering) {
    for i in 0..keys.len() - 1 {
        let t = keys[i + 1];
        let mut j = i as isize;
        while j >= 0 && cmp(&t, &keys[j as usize]) == Ordering::Less {
            keys[j as usize + 1] = keys[j as usize];
            j -= 1;
        }
        keys[(j + 1) as usize] = t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_items_are_unstable_like_dotnet() {
        // [2a, 2b, 1]: the network swaps 0 and 2, then leaves 1 and 2: [1, 2b, 2a]
        let mut v = [(2, 'a'), (2, 'b'), (1, 'c')];
        sort(&mut v, |x, y| x.0.cmp(&y.0));
        assert_eq!(v, [(1, 'c'), (2, 'b'), (2, 'a')]);
    }

    #[test]
    fn sorts_large_inputs() {
        let mut v: Vec<i32> = (0..500).map(|i| (i * 7919) % 503).collect();
        sort(&mut v, |a, b| a.cmp(b));
        assert!(v.windows(2).all(|w| w[0] <= w[1]));
        let mut d: Vec<i32> = (0..100).rev().collect();
        sort(&mut d, |a, b| a.cmp(b));
        assert_eq!(d, (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn nan_sorts_first() {
        let mut v = [3.0, f64::NAN, 1.0];
        sort(&mut v, |a, b| compare_f64(*a, *b));
        assert!(v[0].is_nan() && v[1] == 1.0 && v[2] == 3.0);
    }
}
