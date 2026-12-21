"""CA hook of the Mistral Vibe harness image (design D9 of change mistral-vibe-harness).

The prefix's python imports this module at every start (site runs sitecustomize after adding the
prefix's site-packages). It makes the instance CA that DF_HARNESS_CA_FILE names trusted by every
SSL context Vibe creates:

- truststore.SSLContext is patched with a subclass that loads the CA file in __init__. Vibe builds
  the model-request context with truststore.SSLContext directly (enable_system_trust_store
  defaults to true with a config loaded), so a create_default_context wrapper alone never runs for
  it — verified in the spike (task 1.4).
- ssl.create_default_context is wrapped for the non-system-store path and stdlib consumers.
- truststore.inject_into_ssl() switches ssl.SSLContext to the system trust store, as the official
  PyInstaller build does. It runs last, so the injected class is the patched one.

Without the variable nothing changes but the truststore call. With the variable set to an
unusable file the hook fails loudly: site catches exceptions from sitecustomize and only prints
"Error in sitecustomize", so the hook prints the message itself — naming the variable and the
path — and exits non-zero, instead of failing later with a generic certificate error on the first
model request. Tools the agent runs use their own interpreters and CA stores; nothing here leaks
into them (DF_HARNESS_CA_FILE is only read by this file).
"""

import os
import ssl
import sys

CA_VAR = "DF_HARNESS_CA_FILE"


def _fail(message):
    print(f"vibe-harness sitecustomize: {message}", file=sys.stderr)
    sys.exit(1)


def _add_ca(truststore, ca_file):
    # inject_into_ssl() reads SSLContext from the truststore._api module globals, not from the
    # package attribute, so the subclass must be installed in _api as well — patching only
    # truststore.SSLContext leaves the injected class without the CA (found by the live test,
    # task 7.6: the model request failed with CERTIFICATE_VERIFY_FAILED until _api was patched).
    api = sys.modules["truststore._api"]
    original_context = api.SSLContext

    class _CAContext(original_context):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, **kwargs)
            self.load_verify_locations(ca_file)

    api.SSLContext = _CAContext
    truststore.SSLContext = _CAContext

    original_create_default_context = ssl.create_default_context

    def _create_default_context(*args, **kwargs):
        context = original_create_default_context(*args, **kwargs)
        context.load_verify_locations(ca_file)
        return context

    ssl.create_default_context = _create_default_context


def main():
    ca_file = os.environ.get(CA_VAR)
    if ca_file and not (os.path.isfile(ca_file) and os.access(ca_file, os.R_OK)):
        _fail(f"{CA_VAR}={ca_file} is not a readable file")
    try:
        import truststore
    except ImportError:
        if ca_file:
            _fail(f"{CA_VAR}={ca_file} is set but truststore cannot be imported")
        _fail("truststore cannot be imported")
    if ca_file:
        try:
            _add_ca(truststore, ca_file)
        except Exception as exc:
            _fail(f"{CA_VAR}={ca_file} could not be loaded: {exc}")
    truststore.inject_into_ssl()


main()
