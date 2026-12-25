//! Affine transforms in column-major order.

/// A column-major 4x4 matrix.
pub(crate) type Matrix = [f64; 16];

pub(crate) const IDENTITY: Matrix = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// `a * b`.
pub(crate) fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|at| {
        (0..4)
            .map(|k| a[k * 4 + at % 4] * b[at / 4 * 4 + k])
            .sum::<f64>()
    })
}

/// Transform from a position, a rotation quaternion (x, y, z, w), and a scale.
pub(crate) fn compose(position: [f64; 3], rotation: [f64; 4], scale: [f64; 3]) -> Matrix {
    let [x, y, z, w] = rotation;
    [
        (1.0 - 2.0 * (y * y + z * z)) * scale[0],
        2.0 * (x * y + z * w) * scale[0],
        2.0 * (x * z - y * w) * scale[0],
        0.0,
        2.0 * (x * y - z * w) * scale[1],
        (1.0 - 2.0 * (x * x + z * z)) * scale[1],
        2.0 * (y * z + x * w) * scale[1],
        0.0,
        2.0 * (x * z + y * w) * scale[2],
        2.0 * (y * z - x * w) * scale[2],
        (1.0 - 2.0 * (x * x + y * y)) * scale[2],
        0.0,
        position[0],
        position[1],
        position[2],
        1.0,
    ]
}

/// Move a point.
pub(crate) fn point(m: &Matrix, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| m[k] * p[0] + m[4 + k] * p[1] + m[8 + k] * p[2] + m[12 + k])
}

/// The matrix that moves normals: the cofactors of the upper 3x3 part, as columns.
/// It points the right way for reflections too, and needs no division.
pub(crate) fn normal_matrix(m: &Matrix) -> [[f64; 3]; 3] {
    let c = |column: usize| [m[column * 4], m[column * 4 + 1], m[column * 4 + 2]];
    let (a, b, c) = (c(0), c(1), c(2));
    let sign = if determinant(m) < 0.0 { -1.0 } else { 1.0 };
    [cross(b, c), cross(c, a), cross(a, b)].map(|column| column.map(|value| value * sign))
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Determinant of the upper 3x3 part.
pub(crate) fn determinant(m: &Matrix) -> f64 {
    let bc = cross([m[4], m[5], m[6]], [m[8], m[9], m[10]]);
    m[0] * bc[0] + m[1] * bc[1] + m[2] * bc[2]
}

/// The longest edge that the transform gives a unit cube.
pub(crate) fn largest_scale(m: &Matrix) -> f64 {
    (0..3)
        .map(|c| (m[c * 4].powi(2) + m[c * 4 + 1].powi(2) + m[c * 4 + 2].powi(2)).sqrt())
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn compose_rotates_then_moves() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        // A quarter turn around y takes +z to +x.
        let m = compose([1.0, 2.0, 3.0], [0.0, half, 0.0, half], [2.0; 3]);
        assert!(close(point(&m, [0.0, 0.0, 1.0]), [3.0, 2.0, 3.0]));
        let same = multiply(&m, &IDENTITY);
        assert!(same.iter().zip(m).all(|(a, b)| (a - b).abs() < 1e-12));
    }

    #[test]
    fn normals_stay_perpendicular_under_uneven_and_mirrored_scale() {
        for scale in [[1.0, 3.0, 1.0], [-1.0, 3.0, 1.0]] {
            let m = compose([0.0; 3], [0.0, 0.0, 0.0, 1.0], scale);
            let n = normal_matrix(&m);
            // The plane x + y = 0 with normal (1, 1, 0).
            let normal: [f64; 3] = std::array::from_fn(|k| n[0][k] + n[1][k]);
            let edge = point(&m, [1.0, -1.0, 0.0]);
            let dot: f64 = normal.iter().zip(edge).map(|(a, b)| a * b).sum();
            assert!(dot.abs() < 1e-9, "{normal:?}");
            // The outside stays outside.
            let outside = point(&m, [1.0, 1.0, 0.0]);
            assert!(normal.iter().zip(outside).map(|(a, b)| a * b).sum::<f64>() > 0.0);
        }
    }
}
