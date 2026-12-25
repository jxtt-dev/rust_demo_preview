//! Height fit through scattered ground points.
//!
//! The fit goes from a coarse grid to the full grid. Each level takes the
//! doubled previous level, moves the cells around the points by the remaining
//! error, and relaxes all other cells to a smooth sheet. The smooth sheet
//! keeps slopes going across gaps, which fits hills better than a flat blend.

use rayon::prelude::*;

/// Side of the first grid.
const START_SIDE: usize = 9;
/// Rounds of correction and relaxation per level.
const ROUNDS: usize = 3;
/// Relaxation steps per round.
const STEPS: usize = 20;
/// Step size of the smooth-sheet relaxation; below 0.5 it cannot diverge.
const RELAXATION: f32 = 0.45;
/// Weight below which a cell is not held by the points around it.
const HOLD_WEIGHT: f32 = 0.02;
/// Damping of the correction at cells that a point only touches.
const WEIGHT_DAMPING: f32 = 0.05;

/// One known height in grid coordinates.
#[derive(Debug, Clone, Copy)]
pub(super) struct Point {
    pub(super) column: f32,
    pub(super) row: f32,
    pub(super) height: f32,
    /// Trust in the height; 1 for a measured point.
    pub(super) weight: f32,
}

impl Point {
    /// The same point in a grid of another step.
    pub(super) fn scaled(self, scale: f32) -> Self {
        Self {
            column: self.column * scale,
            row: self.row * scale,
            ..self
        }
    }
}

/// Distance to the nearest point for every cell.
pub(super) struct Coverage {
    side: usize,
    /// Distance in metres.
    pub(super) distance: Vec<f32>,
    /// Index of the nearest point.
    pub(super) nearest: Vec<u32>,
}

/// Split a grid coordinate into a cell index and the share of the next cell.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the coordinate is clamped to the grid before the cast"
)]
fn split(value: f32, side: usize) -> (usize, f32) {
    let value = value.clamp(0.0, (side - 1) as f32);
    let cell = (value as usize).min(side - 2);
    (cell, value - cell as f32)
}

impl Coverage {
    /// Two-pass distance transform over a `side` by `side` grid.
    pub(super) fn new(side: usize, step: f32, points: &[Point]) -> Self {
        let mut distance = vec![f32::INFINITY; side * side];
        let mut nearest = vec![0_u32; side * side];
        for (index, point) in points.iter().enumerate() {
            let (column, x) = split(point.column, side);
            let (row, z) = split(point.row, side);
            let (right, below) = (usize::from(x >= 0.5), usize::from(z >= 0.5));
            let cell = (row + below) * side + column + right;
            let away = (x - right as f32).hypot(z - below as f32) * step;
            if away < distance[cell] {
                distance[cell] = away;
                nearest[cell] = u32::try_from(index).expect("the sample count is capped");
            }
        }
        let mut coverage = Self {
            side,
            distance,
            nearest,
        };
        let diagonal = step * std::f32::consts::SQRT_2;
        let before = [
            (-1, 0, step),
            (0, -1, step),
            (-1, -1, diagonal),
            (1, -1, diagonal),
        ];
        for row in 0..side {
            for column in 0..side {
                coverage.pull(column, row, &before);
            }
        }
        let after = before.map(|(x, z, cost)| (-x, -z, cost));
        for row in (0..side).rev() {
            for column in (0..side).rev() {
                coverage.pull(column, row, &after);
            }
        }
        coverage
    }

    /// Take the nearest point of a neighbour when it is closer.
    fn pull(&mut self, column: usize, row: usize, steps: &[(isize, isize, f32)]) {
        let cell = row * self.side + column;
        for (x, z, cost) in steps {
            let (Some(near_column), Some(near_row)) =
                (column.checked_add_signed(*x), row.checked_add_signed(*z))
            else {
                continue;
            };
            if near_column >= self.side || near_row >= self.side {
                continue;
            }
            let near = near_row * self.side + near_column;
            let through = self.distance[near] + cost;
            if through < self.distance[cell] {
                self.distance[cell] = through;
                self.nearest[cell] = self.nearest[near];
            }
        }
    }

    /// Cells farther than `gap` from every point that connect to the border.
    pub(super) fn border_region(&self, gap: f32) -> Vec<bool> {
        let side = self.side;
        let mut region = vec![false; side * side];
        let mut open: Vec<usize> = (0..side)
            .flat_map(|i| [i, (side - 1) * side + i, i * side, i * side + side - 1])
            .collect();
        while let Some(cell) = open.pop() {
            if region[cell] || self.distance[cell] <= gap {
                continue;
            }
            region[cell] = true;
            let (column, row) = (cell % side, cell / side);
            if column > 0 {
                open.push(cell - 1);
            }
            if column + 1 < side {
                open.push(cell + 1);
            }
            if row > 0 {
                open.push(cell - side);
            }
            if row + 1 < side {
                open.push(cell + side);
            }
        }
        region
    }
}

/// Mean of the four neighbours of every cell; the border repeats itself.
pub(super) fn neighbour_mean(side: usize, grid: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; side * side];
    out.par_chunks_mut(side)
        .enumerate()
        .for_each(|(row, line)| {
            let here = &grid[row * side..][..side];
            let above = &grid[row.saturating_sub(1) * side..][..side];
            let below = &grid[(row + 1).min(side - 1) * side..][..side];
            for (column, value) in line.iter_mut().enumerate() {
                let left = here[column.saturating_sub(1)];
                let right = here[(column + 1).min(side - 1)];
                *value = (left + right + above[column] + below[column]) * 0.25;
            }
        });
    out
}

/// Double a grid: `n` points become `2n - 1`.
fn double(side: usize, grid: &[f32]) -> Vec<f32> {
    let next = side * 2 - 1;
    let mut out = vec![0.0; next * next];
    out.par_chunks_mut(next)
        .enumerate()
        .for_each(|(row, line)| {
            let top = &grid[row / 2 * side..][..side];
            let bottom = &grid[row.div_ceil(2) * side..][..side];
            for (column, value) in line.iter_mut().enumerate() {
                let (left, right) = (column / 2, column.div_ceil(2));
                *value = (top[left] + top[right] + bottom[left] + bottom[right]) * 0.25;
            }
        });
    out
}

/// The four cells around a point with their bilinear weights.
fn corners(side: usize, point: Point, scale: f32) -> [(usize, f32); 4] {
    let (column, x) = split(point.column * scale, side);
    let (row, z) = split(point.row * scale, side);
    let cell = row * side + column;
    [
        (cell, (1.0 - x) * (1.0 - z)),
        (cell + 1, x * (1.0 - z)),
        (cell + side, (1.0 - x) * z),
        (cell + side + 1, x * z),
    ]
}

/// Height of a `side` by `side` grid at the place of `point`.
pub(super) fn sample(side: usize, grid: &[f32], point: Point) -> f32 {
    corners(side, point, 1.0)
        .iter()
        .map(|(cell, share)| grid[*cell] * share)
        .sum()
}

/// Move the held cells by the remaining error of the points around them.
fn correct(
    level: usize,
    scale: f32,
    points: &[Point],
    weight: &[f32],
    held: &[bool],
    grid: &mut [f32],
) {
    let mut error = vec![0.0_f32; level * level];
    for point in points {
        let around = corners(level, *point, scale);
        let now: f32 = around.iter().map(|(cell, share)| grid[*cell] * share).sum();
        for (cell, share) in around {
            error[cell] += point.weight * share * share * (point.height - now);
        }
    }
    for (cell, value) in grid.iter_mut().enumerate() {
        if held[cell] {
            *value += error[cell] / (weight[cell] + WEIGHT_DAMPING);
        }
    }
}

/// Move the free cells one step towards a smooth sheet.
fn relax(level: usize, held: &[bool], tension: f32, grid: &mut [f32]) {
    let once = neighbour_mean(level, grid);
    let twice = neighbour_mean(level, &once);
    grid.par_iter_mut().enumerate().for_each(|(cell, value)| {
        if !held[cell] {
            let bend = *value - 2.0 * once[cell] + twice[cell];
            let stretch = *value - once[cell];
            *value -= RELAXATION * ((1.0 - tension) * bend + tension * stretch);
        }
    });
}

/// Fit a `side` by `side` height grid through `points`.
///
/// `side` must be `START_SIDE` doubled any number of times (9, 17, 33, ...).
/// `tension` goes from 0 for a smooth sheet, which keeps slopes going, to 1
/// for a stretched one, which stays between the heights around a gap.
pub(super) fn fit(side: usize, points: &[Point], tension: f32) -> Vec<f32> {
    let (sum, total) = points
        .iter()
        .fold((0.0_f64, 0.0_f64), |(sum, total), point| {
            let weight = f64::from(point.weight);
            (sum + weight * f64::from(point.height), total + weight)
        });
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a mean height needs no more than f32 precision"
    )]
    let mean = if total > 0.0 {
        (sum / total) as f32
    } else {
        0.0
    };
    let mut level = START_SIDE;
    let mut grid = vec![mean; level * level];
    loop {
        let scale = (level - 1) as f32 / (side - 1) as f32;
        let mut weight = vec![0.0_f32; level * level];
        for point in points {
            for (cell, share) in corners(level, *point, scale) {
                weight[cell] += point.weight * share * share;
            }
        }
        let held: Vec<bool> = weight.iter().map(|weight| *weight > HOLD_WEIGHT).collect();
        for _ in 0..ROUNDS {
            correct(level, scale, points, &weight, &held, &mut grid);
            for _ in 0..STEPS {
                relax(level, &held, tension, &mut grid);
            }
        }
        if level >= side {
            return grid;
        }
        grid = double(level, &grid);
        level = level * 2 - 1;
    }
}
