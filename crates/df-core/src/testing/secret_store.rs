//! In-memory fake of [`SecretStore`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use secrecy::SecretString;

use crate::seams::{SecretError, SecretStore};
use crate::secret_ref::SecretRef;

#[derive(Default)]
struct SecretStoreState {
    calls: Vec<SecretRef>,
    entries: HashMap<SecretRef, Result<SecretString, SecretError>>,
    created: Vec<(SecretRef, SecretString)>,
    replace_error: Option<SecretError>,
    check_errors: HashMap<SecretRef, SecretError>,
}

/// In-memory fake [`SecretStore`] that records [`SecretRef`] lookups and returns seeded secrets.
#[derive(Clone, Default)]
pub struct FakeSecretStore {
    state: Arc<Mutex<SecretStoreState>>,
}

impl FakeSecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns all [`SecretRef`] lookups recorded so far.
    pub fn calls(&self) -> Vec<SecretRef> {
        self.state.lock().expect("lock poisoned").calls.clone()
    }

    /// Returns the values stored by `create_if_absent`, in order.
    pub fn created(&self) -> Vec<(SecretRef, SecretString)> {
        self.state.lock().expect("lock poisoned").created.clone()
    }

    /// Seeds a secret value for `r`.
    pub fn insert(&self, r: &SecretRef, value: impl Into<String>) {
        self.state
            .lock()
            .expect("lock poisoned")
            .entries
            .insert(r.clone(), Ok(SecretString::from(value.into())));
    }

    /// Seeds an error for `r`.
    pub fn insert_error(&self, r: &SecretRef, err: SecretError) {
        self.state
            .lock()
            .expect("lock poisoned")
            .entries
            .insert(r.clone(), Err(err));
    }

    /// Makes every later [`SecretStore::replace`] fail with `err`; `None` lets it work again.
    pub fn fail_replace(&self, err: Option<SecretError>) {
        self.state.lock().expect("lock poisoned").replace_error = err;
    }

    /// Makes [`SecretStore::check`] of `r` fail with `reason`, as a store with path rules does.
    pub fn reject(&self, r: &SecretRef, reason: &str) {
        self.state
            .lock()
            .expect("lock poisoned")
            .check_errors
            .insert(
                r.clone(),
                SecretError::InvalidReference {
                    reference: r.clone(),
                    reason: reason.into(),
                },
            );
    }

    /// Deletes the seeded or created entry for `r`.
    pub fn remove(&self, r: &SecretRef) {
        self.state.lock().expect("lock poisoned").entries.remove(r);
    }
}

#[async_trait]
impl SecretStore for FakeSecretStore {
    fn check(&self, r: &SecretRef) -> Result<(), SecretError> {
        match self
            .state
            .lock()
            .expect("lock poisoned")
            .check_errors
            .get(r)
        {
            Some(err) => Err(err.clone()),
            None => Ok(()),
        }
    }

    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError> {
        let mut state = self.state.lock().expect("lock poisoned");
        state.calls.push(r.clone());
        match state.entries.get(r) {
            Some(Ok(secret)) => Ok(secret.clone()),
            Some(Err(err)) => Err(err.clone()),
            None => Err(SecretError::NotFound(r.clone())),
        }
    }

    async fn create_if_absent(
        &self,
        r: &SecretRef,
        value: &SecretString,
    ) -> Result<SecretString, SecretError> {
        let mut state = self.state.lock().expect("lock poisoned");
        state.calls.push(r.clone());
        if let Some(entry) = state.entries.get(r) {
            return entry.clone();
        }
        state.entries.insert(r.clone(), Ok(value.clone()));
        state.created.push((r.clone(), value.clone()));
        Ok(value.clone())
    }

    async fn replace(&self, r: &SecretRef, value: &SecretString) -> Result<(), SecretError> {
        let mut state = self.state.lock().expect("lock poisoned");
        if let Some(err) = state.replace_error.clone() {
            return Err(err);
        }
        if !state.entries.contains_key(r) {
            return Err(SecretError::NotFound(r.clone()));
        }
        state.entries.insert(r.clone(), Ok(value.clone()));
        Ok(())
    }

    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.state.lock().expect("lock poisoned").entries.remove(r);
        Ok(())
    }
}
