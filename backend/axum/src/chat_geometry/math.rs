//! Pure, deterministic geometry math for chat embeddings.
//!
//! This module deliberately has no persistence, runtime, or provider dependencies.
//! Callers must partition vectors by workspace and model version before invoking it.

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GeometryMathError {
    #[error("a geometry operation requires at least one vector")]
    EmptyInput,
    #[error("embedding vectors must have the same non-zero dimension")]
    DimensionMismatch,
    #[error("embedding vectors must contain only finite values")]
    NonFiniteValue,
    #[error("dense eigendecomposition is limited to {limit} vectors; received {actual}")]
    DenseLimitExceeded { limit: usize, actual: usize },
    #[error("the dense eigendecomposition limit must be positive")]
    InvalidDenseLimit,
}

fn validate_vectors(vectors: &[Vec<f32>]) -> Result<usize, GeometryMathError> {
    let first = vectors.first().ok_or(GeometryMathError::EmptyInput)?;
    let dimension = first.len();
    if dimension == 0 || vectors.iter().any(|vector| vector.len() != dimension) {
        return Err(GeometryMathError::DimensionMismatch);
    }
    if vectors.iter().flatten().any(|value| !value.is_finite()) {
        return Err(GeometryMathError::NonFiniteValue);
    }
    Ok(dimension)
}

/// Cosine similarity for two finite, equal-dimensional vectors.
/// Returns None for empty, mismatched, non-finite, or zero-norm inputs.
pub fn cosine_similarity(left: &[f32], right: &[f32]) -> Option<f64> {
    if left.is_empty()
        || left.len() != right.len()
        || left.iter().chain(right).any(|value| !value.is_finite())
    {
        return None;
    }
    let mut dot = 0.0_f64;
    let mut left_norm = 0.0_f64;
    let mut right_norm = 0.0_f64;
    for (&a, &b) in left.iter().zip(right) {
        let a = f64::from(a);
        let b = f64::from(b);
        dot += a * b;
        left_norm += a * a;
        right_norm += b * b;
    }
    if left_norm <= f64::EPSILON || right_norm <= f64::EPSILON {
        return None;
    }
    Some((dot / (left_norm.sqrt() * right_norm.sqrt())).clamp(-1.0, 1.0))
}

/// Compute a normalized arithmetic centroid. The output retains the input dimension.
pub fn normalized_centroid(vectors: &[Vec<f32>]) -> Result<Vec<f32>, GeometryMathError> {
    let dimension = validate_vectors(vectors)?;
    let mut centroid = vec![0.0_f64; dimension];
    for vector in vectors {
        for (sum, value) in centroid.iter_mut().zip(vector) {
            *sum += f64::from(*value);
        }
    }
    let count = vectors.len() as f64;
    for value in &mut centroid {
        *value /= count;
    }
    let norm = centroid
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    if norm > f64::EPSILON {
        for value in &mut centroid {
            *value /= norm;
        }
    }
    Ok(centroid.into_iter().map(|value| value as f32).collect())
}

/// Project vectors into two deterministic principal coordinates using the
/// centered Gram matrix (the dual form of PCA). The dense eigensolver operates
/// on chat count, not embedding dimension, and is guarded by dense_limit.
pub fn pca_2d(
    vectors: &[Vec<f32>],
    dense_limit: usize,
) -> Result<Vec<[f64; 2]>, GeometryMathError> {
    if dense_limit == 0 {
        return Err(GeometryMathError::InvalidDenseLimit);
    }
    let _dimension = validate_vectors(vectors)?;
    let count = vectors.len();
    if count > dense_limit {
        return Err(GeometryMathError::DenseLimitExceeded {
            limit: dense_limit,
            actual: count,
        });
    }
    if count == 1 {
        return Ok(vec![[0.0, 0.0]]);
    }

    let mut gram = vec![vec![0.0_f64; count]; count];
    for i in 0..count {
        for j in i..count {
            let dot = vectors[i]
                .iter()
                .zip(&vectors[j])
                .map(|(&a, &b)| f64::from(a) * f64::from(b))
                .sum::<f64>();
            gram[i][j] = dot;
            gram[j][i] = dot;
        }
    }

    let row_means = gram
        .iter()
        .map(|row| row.iter().sum::<f64>() / count as f64)
        .collect::<Vec<_>>();
    let grand_mean = row_means.iter().sum::<f64>() / count as f64;
    for i in 0..count {
        for j in 0..count {
            gram[i][j] = gram[i][j] - row_means[i] - row_means[j] + grand_mean;
        }
    }

    let (eigenvalues, eigenvectors) = symmetric_jacobi(gram);
    let mut order = (0..count).collect::<Vec<_>>();
    order.sort_by(|&a, &b| {
        eigenvalues[b]
            .total_cmp(&eigenvalues[a])
            .then_with(|| a.cmp(&b))
    });

    let mut coordinates = vec![[0.0_f64; 2]; count];
    for axis in 0..2 {
        let Some(&eigen_index) = order.get(axis) else {
            continue;
        };
        let eigenvalue = eigenvalues[eigen_index].max(0.0);
        if eigenvalue <= 1e-12 {
            continue;
        }
        let scale = eigenvalue.sqrt();
        let column = (0..count)
            .map(|row| eigenvectors[row][eigen_index])
            .collect::<Vec<_>>();
        let pivot = column
            .iter()
            .enumerate()
            .max_by(|(ia, a), (ib, b)| a.abs().total_cmp(&b.abs()).then_with(|| ib.cmp(ia)))
            .map(|(_, value)| *value)
            .unwrap_or(1.0);
        let sign = if pivot < 0.0 { -1.0 } else { 1.0 };
        for row in 0..count {
            coordinates[row][axis] = column[row] * scale * sign;
        }
    }
    Ok(coordinates)
}

/// Jacobi rotations for a real symmetric matrix. Eigenvectors are returned as
/// columns. Stable pivot selection and a fixed sweep cap make the result repeatable.
fn symmetric_jacobi(mut matrix: Vec<Vec<f64>>) -> (Vec<f64>, Vec<Vec<f64>>) {
    let size = matrix.len();
    let mut eigenvectors = vec![vec![0.0_f64; size]; size];
    for i in 0..size {
        eigenvectors[i][i] = 1.0;
    }
    if size < 2 {
        return ((0..size).map(|i| matrix[i][i]).collect(), eigenvectors);
    }

    let max_iterations = size.saturating_mul(size).saturating_mul(64).max(1);
    for _ in 0..max_iterations {
        let mut p = 0;
        let mut q = 1;
        let mut largest = 0.0_f64;
        for i in 0..size {
            for j in (i + 1)..size {
                let candidate = matrix[i][j].abs();
                if candidate > largest {
                    largest = candidate;
                    p = i;
                    q = j;
                }
            }
        }
        if largest <= 1e-12 {
            break;
        }

        let app = matrix[p][p];
        let aqq = matrix[q][q];
        let apq = matrix[p][q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let cosine = 1.0 / (1.0 + t * t).sqrt();
        let sine = t * cosine;

        matrix[p][p] = app - t * apq;
        matrix[q][q] = aqq + t * apq;
        matrix[p][q] = 0.0;
        matrix[q][p] = 0.0;

        for k in 0..size {
            if k != p && k != q {
                let mkp = matrix[k][p];
                let mkq = matrix[k][q];
                matrix[k][p] = cosine * mkp - sine * mkq;
                matrix[p][k] = matrix[k][p];
                matrix[k][q] = sine * mkp + cosine * mkq;
                matrix[q][k] = matrix[k][q];
            }
            let vkp = eigenvectors[k][p];
            let vkq = eigenvectors[k][q];
            eigenvectors[k][p] = cosine * vkp - sine * vkq;
            eigenvectors[k][q] = sine * vkp + cosine * vkq;
        }
    }

    ((0..size).map(|i| matrix[i][i]).collect(), eigenvectors)
}

/// Adaptive deterministic PCA. Uses dense Jacobi eigendecomposition up to
/// dense_limit chats and a matrix-free iterative solver above that threshold.
pub fn pca_2d_adaptive(
    vectors: &[Vec<f32>],
    dense_limit: usize,
) -> Result<Vec<[f64; 2]>, GeometryMathError> {
    if dense_limit == 0 {
        return Err(GeometryMathError::InvalidDenseLimit);
    }
    if vectors.len() <= dense_limit {
        pca_2d(vectors, dense_limit)
    } else {
        pca_2d_iterative(vectors)
    }
}

/// Matrix-free principal-component projection. The covariance operator is
/// applied as Xᵀ(Xv), avoiding an n×n dense matrix for large chat collections.
fn pca_2d_iterative(vectors: &[Vec<f32>]) -> Result<Vec<[f64; 2]>, GeometryMathError> {
    let dimension = validate_vectors(vectors)?;
    let count = vectors.len();
    if count == 1 {
        return Ok(vec![[0.0, 0.0]]);
    }
    let means = (0..dimension)
        .map(|column| {
            vectors
                .iter()
                .map(|row| f64::from(row[column]))
                .sum::<f64>()
                / count as f64
        })
        .collect::<Vec<_>>();
    let centered = vectors
        .iter()
        .map(|row| {
            row.iter()
                .zip(&means)
                .map(|(&value, mean)| f64::from(value) - mean)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();

    let apply_covariance = |axis: &[f64]| -> Vec<f64> {
        let projections = centered
            .iter()
            .map(|row| row.iter().zip(axis).map(|(a, b)| a * b).sum::<f64>())
            .collect::<Vec<_>>();
        (0..dimension)
            .map(|column| {
                centered
                    .iter()
                    .zip(&projections)
                    .map(|(row, projection)| row[column] * projection)
                    .sum::<f64>()
            })
            .collect()
    };
    let normalize = |values: &mut [f64]| -> bool {
        let norm = values.iter().map(|value| value * value).sum::<f64>().sqrt();
        if norm <= 1e-12 || !norm.is_finite() {
            return false;
        }
        for value in values {
            *value /= norm;
        }
        true
    };
    let mut axes: Vec<Vec<f64>> = Vec::new();
    for component in 0..2 {
        let mut axis = (0..dimension)
            .map(|index| {
                let seed = (index + 1) as f64;
                if component == 0 {
                    seed.sin() + 0.5
                } else {
                    seed.cos() - 0.25
                }
            })
            .collect::<Vec<_>>();
        for existing in &axes {
            let projection = axis.iter().zip(existing).map(|(a, b)| a * b).sum::<f64>();
            for (value, basis) in axis.iter_mut().zip(existing) {
                *value -= projection * basis;
            }
        }
        if !normalize(&mut axis) {
            continue;
        }
        for _ in 0..96 {
            let mut next = apply_covariance(&axis);
            for existing in &axes {
                let projection = next.iter().zip(existing).map(|(a, b)| a * b).sum::<f64>();
                for (value, basis) in next.iter_mut().zip(existing) {
                    *value -= projection * basis;
                }
            }
            if !normalize(&mut next) {
                break;
            }
            let alignment = axis.iter().zip(&next).map(|(a, b)| a * b).sum::<f64>();
            axis = next;
            if alignment.abs() > 1.0 - 1e-10 {
                break;
            }
        }
        let pivot = axis
            .iter()
            .enumerate()
            .max_by(|(ia, a), (ib, b)| a.abs().total_cmp(&b.abs()).then_with(|| ib.cmp(ia)))
            .map(|(_, value)| *value)
            .unwrap_or(1.0);
        if pivot < 0.0 {
            for value in &mut axis {
                *value = -*value;
            }
        }
        axes.push(axis);
    }
    let mut coordinates = vec![[0.0_f64; 2]; count];
    for (row_index, row) in centered.iter().enumerate() {
        for (axis_index, axis) in axes.iter().enumerate().take(2) {
            coordinates[row_index][axis_index] =
                row.iter().zip(axis).map(|(a, b)| a * b).sum::<f64>();
        }
    }
    Ok(coordinates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_similarity_handles_parallel_orthogonal_and_opposite_vectors() {
        assert!((cosine_similarity(&[1.0, 0.0], &[2.0, 0.0]).unwrap() - 1.0).abs() < 1e-12);
        assert!(cosine_similarity(&[1.0, 0.0], &[0.0, 1.0]).unwrap().abs() < 1e-12);
        assert!((cosine_similarity(&[1.0, 0.0], &[-1.0, 0.0]).unwrap() + 1.0).abs() < 1e-12);
        assert!(cosine_similarity(&[0.0, 0.0], &[1.0, 0.0]).is_none());
    }

    #[test]
    fn centroid_is_normalized_and_deterministic() {
        let vectors = vec![vec![1.0, 0.0], vec![1.0, 0.0]];
        assert_eq!(normalized_centroid(&vectors).unwrap(), vec![1.0, 0.0]);
    }

    #[test]
    fn centroid_rejects_mismatched_or_non_finite_vectors() {
        assert_eq!(
            normalized_centroid(&[vec![1.0], vec![1.0, 2.0]]),
            Err(GeometryMathError::DimensionMismatch)
        );
        assert_eq!(
            normalized_centroid(&[vec![f32::NAN]]),
            Err(GeometryMathError::NonFiniteValue)
        );
    }

    #[test]
    fn pca_is_centered_deterministic_and_returns_two_dimensions() {
        let vectors = vec![
            vec![1.0, 0.0],
            vec![0.0, 1.0],
            vec![-1.0, 0.0],
            vec![0.0, -1.0],
        ];
        let first = pca_2d(&vectors, 512).unwrap();
        let second = pca_2d(&vectors, 512).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.len(), 4);
        assert!(first.iter().flatten().all(|value| value.is_finite()));
        assert!((first.iter().map(|point| point[0]).sum::<f64>()).abs() < 1e-8);
        assert!((first.iter().map(|point| point[1]).sum::<f64>()).abs() < 1e-8);
    }

    #[test]
    fn pca_enforces_dense_limit() {
        assert_eq!(
            pca_2d(&[vec![1.0], vec![0.0]], 1),
            Err(GeometryMathError::DenseLimitExceeded {
                limit: 1,
                actual: 2
            })
        );
        assert_eq!(
            pca_2d(&[vec![1.0]], 0),
            Err(GeometryMathError::InvalidDenseLimit)
        );
    }

    #[test]
    fn adaptive_pca_uses_iterative_solver_above_dense_limit() {
        let vectors = (0..520)
            .map(|index| vec![index as f32, (index % 7) as f32, (index % 13) as f32])
            .collect::<Vec<_>>();
        let coordinates = pca_2d_adaptive(&vectors, 512).unwrap();
        assert_eq!(coordinates.len(), 520);
        assert!(coordinates.iter().flatten().all(|value| value.is_finite()));
    }

    #[test]
    fn pca_handles_single_chat_and_zero_variance() {
        assert_eq!(pca_2d(&[vec![1.0, 2.0]], 512).unwrap(), vec![[0.0, 0.0]]);
        assert_eq!(
            pca_2d(&[vec![1.0], vec![1.0], vec![1.0]], 512).unwrap(),
            vec![[0.0, 0.0]; 3]
        );
    }
}
