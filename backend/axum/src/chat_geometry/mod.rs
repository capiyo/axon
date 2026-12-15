//! Chat-level geometric analysis built from versioned chat embeddings.
//!
//! The math layer is pure and independently testable; the worker persists
//! derived projections in MongoDB, and the authenticated read API exposes only
//! the requesting user's workspace/model-version partition.

pub mod math;
pub mod worker;

pub use math::{
    cosine_similarity, normalized_centroid, pca_2d, pca_2d_adaptive, GeometryMathError,
};

/// Dense symmetric eigendecomposition is intentionally capped at 512 chats
/// for each workspace and embedding-model-version partition.
pub const DEFAULT_DENSE_EIGEN_LIMIT: usize = 512;

pub use worker::{ChatGeometryError, ChatGeometryWorker};
