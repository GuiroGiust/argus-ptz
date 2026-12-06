use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

#[cfg(test)]
use crate::models::AppError;
use crate::models::{CameraProtocol, ControlConnectionSettings};

use super::traits::{CameraTransport, TransportResult};

/// Boxed future a transport factory returns.
pub type TransportFuture =
    Pin<Box<dyn Future<Output = TransportResult<Box<dyn CameraTransport>>> + Send>>;

pub type TransportFactory = Arc<dyn Fn(ControlConnectionSettings) -> TransportFuture + Send + Sync>;

pub struct TransportRegistry {
    factories: HashMap<CameraProtocol, TransportFactory>,
}

impl TransportRegistry {
    pub fn new() -> Self {
        Self {
            factories: HashMap::new(),
        }
    }

    pub fn register(&mut self, protocol: CameraProtocol, factory: TransportFactory) {
        self.factories.insert(protocol, factory);
    }

    #[cfg(test)]
    pub async fn create(
        &self,
        settings: &ControlConnectionSettings,
    ) -> TransportResult<Box<dyn CameraTransport>> {
        let factory = self
            .factories
            .get(&settings.protocol)
            .ok_or_else(|| AppError::ProtocolNotSupported(settings.protocol.clone()))?;

        factory(settings.clone()).await
    }

    pub fn get_factory(&self, protocol: &CameraProtocol) -> Option<TransportFactory> {
        self.factories.get(protocol).cloned()
    }

    #[cfg(test)]
    pub fn has_protocol(&self, protocol: &CameraProtocol) -> bool {
        self.factories.contains_key(protocol)
    }

    #[cfg(test)]
    pub fn supported_protocols(&self) -> Vec<CameraProtocol> {
        self.factories.keys().cloned().collect()
    }
}

impl Default for TransportRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    #[derive(Debug)]
    struct MockTransport;

    #[async_trait]
    impl CameraTransport for MockTransport {
        async fn send_async(&self, _cmd: Vec<u8>, _delay_ms: u64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_relative(
            &self,
            _pan: f64,
            _tilt: f64,
            _speed: f64,
        ) -> TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_relative(&self, _zoom: f64, _speed: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn send_pan_tilt_absolute(
            &self,
            _pan: f64,
            _tilt: f64,
            _speed: f64,
        ) -> TransportResult<()> {
            Ok(())
        }
        async fn send_zoom_absolute(&self, _zoom: f64, _speed: f64) -> TransportResult<()> {
            Ok(())
        }
        async fn recall_preset(
            &self,
            _pan: f64,
            _tilt: f64,
            _zoom: f64,
            _focus: f64,
        ) -> TransportResult<()> {
            Ok(())
        }
        async fn send_command(&self, _cmd: Vec<u8>) -> TransportResult<()> {
            Ok(())
        }
    }

    fn mock_factory(_settings: ControlConnectionSettings) -> TransportFuture {
        Box::pin(async { Ok(Box::new(MockTransport) as Box<dyn CameraTransport>) })
    }

    #[tokio::test]
    async fn test_registry_new_is_empty() {
        let registry = TransportRegistry::new();
        assert!(registry.supported_protocols().is_empty());
    }

    #[tokio::test]
    async fn test_register_and_create() {
        let mut registry = TransportRegistry::new();
        registry.register(CameraProtocol::ViscaUdp, Arc::new(mock_factory));

        assert!(registry.has_protocol(&CameraProtocol::ViscaUdp));

        let settings = ControlConnectionSettings {
            protocol: CameraProtocol::ViscaUdp,
            ..Default::default()
        };
        let transport = registry.create(&settings).await;
        assert!(transport.is_ok());
    }

    #[tokio::test]
    async fn test_create_unsupported_protocol_fails() {
        let registry = TransportRegistry::new();
        let settings = ControlConnectionSettings {
            protocol: CameraProtocol::ViscaUdp,
            ..Default::default()
        };
        let result = registry.create(&settings).await;
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            AppError::ProtocolNotSupported(_)
        ));
    }

    #[tokio::test]
    async fn test_supported_protocols_list() {
        let mut registry = TransportRegistry::new();
        registry.register(CameraProtocol::ViscaUdp, Arc::new(mock_factory));
        registry.register(CameraProtocol::ViscaSerial, Arc::new(mock_factory));

        let protocols = registry.supported_protocols();
        assert_eq!(protocols.len(), 2);
        assert!(protocols.contains(&CameraProtocol::ViscaUdp));
        assert!(protocols.contains(&CameraProtocol::ViscaSerial));
    }

    #[test]
    fn test_default_is_empty() {
        let registry = TransportRegistry::default();
        assert!(registry.supported_protocols().is_empty());
    }

    #[tokio::test]
    async fn test_register_overwrites_existing() {
        let mut registry = TransportRegistry::new();
        registry.register(CameraProtocol::ObsbotOsc, Arc::new(mock_factory));
        registry.register(
            CameraProtocol::ObsbotOsc,
            Arc::new(|_s| {
                Box::pin(async { Ok(Box::new(MockTransport) as Box<dyn CameraTransport>) })
            }),
        );

        let protocols = registry.supported_protocols();
        assert_eq!(protocols.len(), 1);
    }
}
