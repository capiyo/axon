//! Chat-level geometric analysis built from versioned chat embeddings.
//!
//! Persistence and orchestration are intentionally added in later phases. The
//! math layer is pure so it can be tested without MongoDB or provider services.

pub mod math;
pub mod worker;

pub use math::{
    cosine_similarity, normalized_centroid, pca_2d, pca_2d_adaptive, GeometryMathError,
};

/// Dense symmetric eigendecomposition is intentionally capped at 512 chats
/// for each workspace and embedding-model-version partition.
pub const DEFAULT_DENSE_EIGEN_LIMIT: usize = 512;

pub use worker::{ChatGeometryError, ChatGeometryWorker};
