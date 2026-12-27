use social_model::models;
pub mod browser;
pub mod http;
pub use social_model::models::runtime::{Runtime, RuntimeConfig};

#[cfg(test)]
mod tests {
    use super::{Runtime, RuntimeConfig};

    #[test]
    fn common_and_model_share_one_read_only_runtime_across_threads() {
        RuntimeConfig::init(Runtime::Test).unwrap();
        std::thread::spawn(|| {
            use social_model::models::runtime::RuntimeConfig;
            assert!(RuntimeConfig::is_test());
            assert!(!RuntimeConfig::is_dev());
            assert!(!RuntimeConfig::is_release());
            assert!(RuntimeConfig::init(Runtime::Release).is_err());
        })
        .join()
        .unwrap();
        assert_eq!(RuntimeConfig::get(), Runtime::Test);
    }
}
