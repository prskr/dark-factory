"""The image of one WASM plugin: an image volume of the control plane pod (mounted at /plugins/<name>)."""

load("@rules_img//img:image.bzl", "image_index", "image_manifest")
load("@rules_img//img:layer.bzl", "file_metadata", "image_layer")
load("@rules_img//img:push.bzl", "image_push")
load("//build:optimized.bzl", "optimized")

LINUX_MUSL_PLATFORMS = [
    "//build/platforms:linux_amd64_musl",
    "//build/platforms:linux_arm64_musl",
]

def plugin_image(name, src, repository):
    """Creates `<name>_plugin`, `plugin_<name>_{layer,manifest,image,digest,oci_layout}` and `push_plugin_<name>`.

    The component is architecture independent, so both platforms reference the same layer.

    Args:
      name: plugin name, for example `forgejo`.
      src: label of the plugin crate.
      repository: repository below ghcr.io, for example `prskr/dark-factory/plugin-forgejo`.
    """

    # Shipped components are optimized builds even without `-c opt`: ~0.3 MB instead of ~6.9 MB.
    optimized(
        name = name + "_plugin",
        src = src,
    )

    image_layer(
        name = "plugin_%s_layer" % name,
        srcs = {"/plugin.wasm": ":%s_plugin" % name},
        file_metadata = {"/plugin.wasm": file_metadata(mode = "0644")},
        include_runfiles = False,
    )

    image_manifest(
        name = "plugin_%s_manifest" % name,
        layers = [":plugin_%s_layer" % name],
    )

    image_index(
        name = "plugin_%s_image" % name,
        manifests = [":plugin_%s_manifest" % name],
        platforms = LINUX_MUSL_PLATFORMS,
        tags = ["oci_image"],
    )

    native.filegroup(
        name = "plugin_%s_digest" % name,
        srcs = [":plugin_%s_image" % name],
        output_group = "digest",
    )

    native.filegroup(
        name = "plugin_%s_oci_layout" % name,
        srcs = [":plugin_%s_image" % name],
        output_group = "oci_layout",
    )

    image_push(
        name = "push_plugin_" + name,
        build_settings = {"TAG": "//build:version"},
        image = ":plugin_%s_image" % name,
        registry = "ghcr.io",
        repository = repository,
        tag = "{{.TAG}}",
        tool_cfg = "target",
    )
