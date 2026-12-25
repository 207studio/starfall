pub use sf_protocol::{FillReceipt, FillRefusal, FillRequest, SecretSlot};

pub trait SecretFiller: Send + Sync {
    fn fill(&self, req: &FillRequest) -> Result<FillReceipt, FillRefusal>;

    fn arm_passkey(&self, _origin: &str, _actor: Option<&str>) -> Result<(), FillRefusal> {
        Err(FillRefusal::NotConfigured)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DenyAllSecretFiller;

impl SecretFiller for DenyAllSecretFiller {
    fn fill(&self, _req: &FillRequest) -> Result<FillReceipt, FillRefusal> {
        Err(FillRefusal::NotConfigured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_secret_filler_fails_closed() {
        let req = FillRequest {
            target: "@e1".into(),
            slot: SecretSlot::Password,
            origin: "example.com".into(),
            actor: None,
            run_id: None,
        };
        assert_eq!(
            DenyAllSecretFiller.fill(&req),
            Err(FillRefusal::NotConfigured)
        );
        assert_eq!(
            DenyAllSecretFiller.arm_passkey("example.com", None),
            Err(FillRefusal::NotConfigured)
        );
    }
}
