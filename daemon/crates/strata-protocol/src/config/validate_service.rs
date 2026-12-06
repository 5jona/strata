use super::helpers::validate_abs_path;
use super::{ConfigValidationError, validate_container_id};

const MAX_SERVICE_SPEC_BYTES: usize = 32_768;

/// Validates a single managed container background service specification.
pub fn validate_service_spec(
    container: &str,
    svc: &crate::config::ContainerServiceSpec,
) -> Result<(), ConfigValidationError> {
    if validate_container_id(&svc.id).is_err() {
        return Err(ConfigValidationError::InvalidService {
            container: container.to_owned(),
            service_id: svc.id.clone(),
            reason: "service id must be 2..=32 ASCII [a-z0-9-] chars starting with letter",
        });
    }
    if svc.name.trim().is_empty() || svc.name.len() > 64 {
        return Err(ConfigValidationError::InvalidService {
            container: container.to_owned(),
            service_id: svc.id.clone(),
            reason: "service name must be 1..=64 characters",
        });
    }
    if svc.command.is_empty() || svc.command[0].trim().is_empty() {
        return Err(ConfigValidationError::InvalidService {
            container: container.to_owned(),
            service_id: svc.id.clone(),
            reason: "service command must not be empty",
        });
    }
    for arg in &svc.command {
        if arg.contains('\0') {
            return Err(ConfigValidationError::InvalidService {
                container: container.to_owned(),
                service_id: svc.id.clone(),
                reason: "service command must not contain NUL bytes",
            });
        }
    }
    if let Some(wd) = &svc.workdir {
        validate_abs_path(container, wd)?;
    }
    for (k, v) in &svc.env {
        if k.is_empty() || k.contains('=') || k.contains('\0') || v.contains('\0') {
            return Err(ConfigValidationError::InvalidService {
                container: container.to_owned(),
                service_id: svc.id.clone(),
                reason: "invalid environment variable key or value",
            });
        }
    }
    let spec_bytes: usize = svc.command.iter().map(String::len).sum::<usize>()
        + svc.workdir.as_ref().map_or(0, String::len)
        + svc
            .env
            .iter()
            .map(|(k, v)| k.len() + v.len())
            .sum::<usize>();
    if spec_bytes > MAX_SERVICE_SPEC_BYTES {
        return Err(ConfigValidationError::InvalidService {
            container: container.to_owned(),
            service_id: svc.id.clone(),
            reason: "service command and env exceed 32 KiB limit",
        });
    }
    Ok(())
}
