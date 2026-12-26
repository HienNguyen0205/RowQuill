use crate::error::AppError;
use std::{collections::HashMap, sync::Mutex};
use zeroize::Zeroizing;

pub trait CredentialStore: Send + Sync {
    fn get(&self, id: &str) -> Result<Option<Zeroizing<String>>, AppError>;
    fn put(&self, id: &str, value: Option<&str>) -> Result<(), AppError>;
}

fn credential_error() -> AppError {
    AppError::new(
        "credentials",
        "Rowquill could not access the operating system credential store.",
        true,
    )
}

#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, Zeroizing<String>>>);

impl CredentialStore for MemorySecrets {
    fn get(&self, id: &str) -> Result<Option<Zeroizing<String>>, AppError> {
        Ok(self
            .0
            .lock()
            .map_err(|_| credential_error())?
            .get(id)
            .cloned())
    }

    fn put(&self, id: &str, value: Option<&str>) -> Result<(), AppError> {
        let mut secrets = self.0.lock().map_err(|_| credential_error())?;
        match value {
            Some(value) => {
                secrets.insert(id.to_owned(), Zeroizing::new(value.to_owned()));
            }
            None => {
                secrets.remove(id);
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
pub struct WindowsSecrets;

#[cfg(windows)]
impl CredentialStore for WindowsSecrets {
    fn get(&self, id: &str) -> Result<Option<Zeroizing<String>>, AppError> {
        let entry = keyring::Entry::new_with_target(&format!("rowquill/{id}"), "Rowquill", id)
            .map_err(|_| credential_error())?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(credential_error()),
        }
    }

    fn put(&self, id: &str, value: Option<&str>) -> Result<(), AppError> {
        let entry = keyring::Entry::new_with_target(&format!("rowquill/{id}"), "Rowquill", id)
            .map_err(|_| credential_error())?;
        let result = match value {
            Some(value) => entry.set_password(value),
            None => match entry.delete_credential() {
                Err(keyring::Error::NoEntry) => Ok(()),
                result => result,
            },
        };
        result.map_err(|_| credential_error())
    }
}
