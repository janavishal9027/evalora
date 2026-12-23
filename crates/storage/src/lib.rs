//! Private object storage for resumes and recordings. Objects are never public:
//! the API checks permissions and streams them.

use std::path::Path as FilePath;
use std::sync::Arc;

use bytes::Bytes;
use futures::StreamExt;
use futures::stream::BoxStream;
use object_store::aws::AmazonS3Builder;
use object_store::local::LocalFileSystem;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("the object does not exist")]
    NotFound,
    #[error("object storage failed: {0}")]
    Backend(#[source] object_store::Error),
    #[error("the storage directory is not usable: {0}")]
    Directory(#[from] std::io::Error),
}

impl From<object_store::Error> for StorageError {
    fn from(error: object_store::Error) -> Self {
        match error {
            object_store::Error::NotFound { .. } => Self::NotFound,
            other => Self::Backend(other),
        }
    }
}

/// Settings for AWS S3 or a compatible service such as MinIO or Cloudflare R2.
#[derive(Clone)]
pub struct S3Config {
    pub bucket: String,
    pub region: String,
    pub endpoint: Option<String>,
    pub access_key_id: String,
    pub secret_access_key: String,
}

#[derive(Clone)]
pub struct Storage(Arc<dyn ObjectStore>);

impl Storage {
    pub fn local(directory: &FilePath) -> Result<Self, StorageError> {
        std::fs::create_dir_all(directory)?;
        Ok(Self(Arc::new(LocalFileSystem::new_with_prefix(directory)?)))
    }

    pub fn s3(config: S3Config) -> Result<Self, StorageError> {
        let mut builder = AmazonS3Builder::new()
            .with_bucket_name(config.bucket)
            .with_region(config.region)
            .with_access_key_id(config.access_key_id)
            .with_secret_access_key(config.secret_access_key);
        if let Some(endpoint) = config.endpoint {
            builder = builder.with_allow_http(endpoint.starts_with("http://")).with_endpoint(endpoint);
        }
        Ok(Self(Arc::new(builder.build()?)))
    }

    /// Stores an object under a new random key and returns the key. Keys never
    /// contain user input, so they cannot escape their folder.
    pub async fn put(&self, folder: &str, bytes: Bytes) -> Result<String, StorageError> {
        let key = format!("{folder}/{}", Uuid::new_v4());
        self.0.put(&Path::from(key.as_str()), bytes.into()).await?;
        Ok(key)
    }

    pub async fn stream(
        &self,
        key: &str,
    ) -> Result<(u64, BoxStream<'static, Result<Bytes, StorageError>>), StorageError> {
        let object = self.0.get(&Path::from(key)).await?;
        let size = object.meta.size;
        Ok((size, object.into_stream().map(|chunk| chunk.map_err(StorageError::from)).boxed()))
    }

    /// Deletes an object. Deleting one that is already gone succeeds.
    pub async fn delete(&self, key: &str) -> Result<(), StorageError> {
        match self.0.delete(&Path::from(key)).await.map_err(StorageError::from) {
            Err(StorageError::NotFound) => Ok(()),
            other => other,
        }
    }

    /// Deletes objects whose database rows are already gone. Failures are logged:
    /// an orphaned file must not fail the user's request.
    pub async fn delete_all(&self, keys: Vec<String>) {
        for key in keys {
            if let Err(error) = self.delete(&key).await {
                tracing::error!(key, %error, "could not delete a stored object");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stores_reads_and_deletes() {
        let directory = std::env::temp_dir().join(format!("evalora-storage-{}", Uuid::new_v4()));
        let storage = Storage::local(&directory).unwrap();
        let key = storage.put("resumes", Bytes::from_static(b"hello")).await.unwrap();
        assert!(key.starts_with("resumes/"));

        let (size, stream) = storage.stream(&key).await.unwrap();
        let body: Vec<u8> = stream.map(|c| c.unwrap().to_vec()).concat().await;
        assert_eq!((size, body.as_slice()), (5, b"hello".as_slice()));

        storage.delete(&key).await.unwrap();
        storage.delete(&key).await.unwrap();
        assert!(matches!(storage.stream(&key).await, Err(StorageError::NotFound)));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
