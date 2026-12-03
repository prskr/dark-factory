//! In-memory fake of [`SecretStore`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use secrecy::SecretString;
use tokio::sync::Notify;

use crate::seams::{SecretError, SecretStore};
use crate::secret_ref::SecretRef;

#[derive(Default)]
struct SecretStoreState {
    calls: Vec<SecretRef>,
    entries: HashMap<SecretRef, Result<SecretString, SecretError>>,
    created: Vec<(SecretRef, SecretString)>,
    replace_error: Option<SecretError>,
    delete_error: Option<SecretError>,
    deleted: Vec<SecretRef>,
    check_errors: HashMap<SecretRef, SecretError>,
    gates: HashMap<SecretRef, Gate>,
}

/// Holds a call of a fake until the test releases it, so a test orders two tasks without timing.
#[derive(Clone, Default)]
pub struct Gate {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

impl Gate {
    /// Called by the held code: announces itself, then waits for [`Gate::release`].
    pub async fn hold(&self) {
        self.entered.notify_one();
        self.release.notified().await;
    }

    /// Resolves once held code has reached the gate.
    pub async fn entered(&self) {
        self.entered.notified().await;
    }

    /// Lets the held call (or the next one) go on.
    pub fn release(&self) {
        self.release.notify_one();
    }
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

    /// Makes every `get` of `r` wait at the returned gate until it is released.
    pub fn hold_get(&self, r: &SecretRef) -> Gate {
        let gate = Gate::default();
        self.state
            .lock()
            .expect("lock poisoned")
            .gates
            .insert(r.clone(), gate.clone());
        gate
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

    /// Makes every later [`SecretStore::delete`] fail with `err`; `None` lets it work again.
    pub fn fail_delete(&self, err: Option<SecretError>) {
        self.state.lock().expect("lock poisoned").delete_error = err;
    }

    /// The references [`SecretStore::delete`] removed, in order.
    pub fn deleted(&self) -> Vec<SecretRef> {
        self.state.lock().expect("lock poisoned").deleted.clone()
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
        let gate = self
            .state
            .lock()
            .expect("lock poisoned")
            .gates
            .get(r)
            .cloned();
        if let Some(gate) = gate {
            gate.hold().await;
        }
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
        let mut state = self.state.lock().expect("lock poisoned");
        if let Some(err) = state.delete_error.clone() {
            return Err(err);
        }
        state.entries.remove(r);
        state.deleted.push(r.clone());
        Ok(())
    }
}
