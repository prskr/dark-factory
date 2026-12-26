//! The form of the sidecar page: the posted values, the definition they make and their markup.
//! Rows of variables and files are added and removed in the browser from a `<template>`.

use df_core::config::SandboxResources;
use df_core::sidecar::{
    PURPOSE_MAX_CHARS, SidecarEnvVar, SidecarField, SidecarFileEntry, SidecarMcpEndpoint,
    SidecarSpec, StartProbe,
};
use df_sandbox_contract::glob::hidden_glob;
use maud::{Markup, html};

use crate::components::forms::{
    INPUT_CLASS, SELECT_CLASS, described_by, field, field_error, form_group, invalid,
    select_chevron,
};
use crate::components::{
    ButtonKind, FormErrors, ICON_BUTTON_CLASS, Icon, action_class, form_error, icon,
};
use crate::htmx::Region;

/// The resources of the form: the Kubernetes name, the suffix of its field names and its label.
const RESOURCES: [(&str, &str, &str); 3] = [
    ("cpu", "cpu", "CPU"),
    ("memory", "memory", "Memory"),
    ("ephemeral-storage", "ephemeral", "Ephemeral storage"),
];
const WARNING_CLASS: &str = "text-xs text-status-limited-fg";
const CHECKBOX_CLASS: &str = "size-4 accent-accent-strong";

/// The form as typed.
#[derive(Debug, Default)]
pub(super) struct Values {
    name: String,
    image: String,
    command: String,
    args: String,
    env: Vec<SidecarEnvVar>,
    ports: String,
    /// Requests and limits as typed, in the order of [`RESOURCES`].
    requests: [String; 3],
    limits: [String; 3],
    /// `tcp`, `http` or `none`.
    probe: String,
    probe_port: String,
    probe_path: String,
    start_timeout: String,
    scratch_path: String,
    scratch_size_limit: String,
    purpose: String,
    mcp: bool,
    mcp_port: String,
    mcp_path: String,
    shared_dir: bool,
    files: Vec<SidecarFileEntry>,
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A port as typed; anything else is 0, which validation refuses.
fn port(text: &str) -> u16 {
    text.trim().parse().unwrap_or(0)
}

impl Values {
    /// The form of a new sidecar.
    pub(super) fn new() -> Self {
        Self::of(&SidecarSpec::new("", ""))
    }

    pub(super) fn of(spec: &SidecarSpec) -> Self {
        let (probe, probe_port, probe_path) = match &spec.start_probe {
            None => ("tcp", String::new(), String::new()),
            Some(StartProbe::Tcp { port }) => ("tcp", port.to_string(), String::new()),
            Some(StartProbe::Http { port, path }) => ("http", port.to_string(), path.clone()),
            Some(StartProbe::None) => ("none", String::new(), String::new()),
        };
        let of = |values: &std::collections::BTreeMap<String, String>| {
            RESOURCES.map(|(name, _, _)| values.get(name).cloned().unwrap_or_default())
        };
        let mcp = spec.mcp.as_ref();
        let ports: Vec<_> = spec.ports.iter().map(ToString::to_string).collect();
        Self {
            name: spec.name.clone(),
            image: spec.image.clone(),
            command: spec.command.join("\n"),
            args: spec.args.join("\n"),
            env: spec.env.clone(),
            ports: ports.join(", "),
            requests: of(&spec.resources.requests),
            limits: of(&spec.resources.limits),
            probe: probe.to_owned(),
            probe_port,
            probe_path,
            start_timeout: spec.start_timeout_seconds.to_string(),
            scratch_path: spec.scratch_path.clone().unwrap_or_default(),
            scratch_size_limit: spec.scratch_size_limit.clone().unwrap_or_default(),
            purpose: spec.purpose.clone(),
            mcp: mcp.is_some(),
            mcp_port: mcp.map_or_default(|mcp| mcp.port.to_string()),
            mcp_path: mcp.map_or_else(|| "/mcp".to_owned(), |mcp| mcp.path.clone()),
            shared_dir: spec.shared_dir,
            files: spec.files.clone(),
        }
    }

    /// Reads a posted form. A row starts at its first field (`env_name`, `file_path`); rows
    /// left empty are dropped.
    pub(super) fn parse(body: &[u8]) -> Self {
        let mut values = Self::default();
        for (name, value) in url::form_urlencoded::parse(body) {
            let value = value.replace("\r\n", "\n");
            match name.as_ref() {
                "name" => values.name = value.trim().to_owned(),
                "image" => values.image = value.trim().to_owned(),
                "command" => values.command = value,
                "args" => values.args = value,
                "env_name" => values.env.push(SidecarEnvVar {
                    name: value.trim().to_owned(),
                    value: String::new(),
                }),
                "env_value" => {
                    if let Some(row) = values.env.last_mut() {
                        row.value = value;
                    }
                }
                "ports" => values.ports = value,
                "start_probe" => values.probe = value,
                "probe_port" => values.probe_port = value.trim().to_owned(),
                "probe_path" => values.probe_path = value.trim().to_owned(),
                "start_timeout" => values.start_timeout = value.trim().to_owned(),
                "scratch_path" => values.scratch_path = value.trim().to_owned(),
                "scratch_size_limit" => values.scratch_size_limit = value.trim().to_owned(),
                "purpose" => values.purpose = value,
                "mcp" => values.mcp = true,
                "mcp_port" => values.mcp_port = value.trim().to_owned(),
                "mcp_path" => values.mcp_path = value.trim().to_owned(),
                "shared_dir" => values.shared_dir = true,
                "file_path" => values.files.push(SidecarFileEntry {
                    path: value.trim().to_owned(),
                    mount: String::new(),
                    executable: false,
                }),
                "file_mount" => {
                    if let Some(row) = values.files.last_mut() {
                        value.trim().clone_into(&mut row.mount);
                    }
                }
                "file_executable" => {
                    if let Some(row) = values.files.last_mut() {
                        row.executable = true;
                    }
                }
                other => values.set_resource(other, value.trim()),
            }
        }
        values
            .env
            .retain(|row| !row.name.is_empty() || !row.value.is_empty());
        values
            .files
            .retain(|row| !row.path.is_empty() || !row.mount.is_empty());
        values
    }

    /// Stores `request_<suffix>` or `limit_<suffix>`; other names are not fields of the form.
    fn set_resource(&mut self, name: &str, value: &str) {
        let typed = self.requests.iter_mut().zip(&mut self.limits);
        for ((_, suffix, _), (request, limit)) in RESOURCES.iter().zip(typed) {
            if name.strip_prefix("request_") == Some(suffix) {
                value.clone_into(request);
            } else if name.strip_prefix("limit_") == Some(suffix) {
                value.clone_into(limit);
            }
        }
    }

    pub(super) fn to_spec(&self) -> SidecarSpec {
        let resources = |typed: &[String; 3]| {
            RESOURCES
                .iter()
                .zip(typed)
                .filter(|(_, value)| !value.is_empty())
                .map(|((name, _, _), value)| ((*name).to_owned(), value.clone()))
                .collect()
        };
        let probe = match self.probe.as_str() {
            "none" => Some(StartProbe::None),
            "http" => Some(StartProbe::Http {
                port: port(&self.probe_port),
                path: self.probe_path.clone(),
            }),
            // TCP without a port is the default probe.
            _ if self.probe_port.is_empty() => None,
            _ => Some(StartProbe::Tcp {
                port: port(&self.probe_port),
            }),
        };
        SidecarSpec {
            command: lines(&self.command),
            args: lines(&self.args),
            env: self.env.clone(),
            ports: self
                .ports
                .split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(port)
                .collect(),
            resources: SandboxResources {
                requests: resources(&self.requests),
                limits: resources(&self.limits),
            },
            start_probe: probe,
            start_timeout_seconds: match self.start_timeout.as_str() {
                "" => SidecarSpec::new("", "").start_timeout_seconds,
                typed => typed.parse().unwrap_or(0),
            },
            scratch_path: Some(self.scratch_path.clone()).filter(|path| !path.is_empty()),
            scratch_size_limit: Some(self.scratch_size_limit.clone())
                .filter(|limit| !limit.is_empty()),
            purpose: self.purpose.trim().to_owned(),
            mcp: self.mcp.then(|| SidecarMcpEndpoint {
                port: port(&self.mcp_port),
                path: self.mcp_path.clone(),
            }),
            shared_dir: self.shared_dir,
            files: self.files.clone(),
            ..SidecarSpec::new(self.name.clone(), self.image.clone())
        }
    }
}

/// The name of the form field that shows the errors of `field`; `""` is the banner of the form.
pub(super) fn field_name(field: &SidecarField) -> String {
    let resource = |prefix: &str, name: &str| {
        let suffix = RESOURCES
            .iter()
            .find(|(resource, _, _)| *resource == name)
            .map_or(name, |(_, suffix, _)| suffix);
        format!("{prefix}_{suffix}")
    };
    match field {
        SidecarField::Sidecars => String::new(),
        SidecarField::Name => "name".into(),
        SidecarField::Image => "image".into(),
        SidecarField::Ports => "ports".into(),
        SidecarField::Env(row) => format!("env{row}"),
        SidecarField::Request(name) => resource("request", name),
        SidecarField::Limit(name) => resource("limit", name),
        SidecarField::StartProbe => "start_probe".into(),
        SidecarField::StartTimeout => "start_timeout".into(),
        SidecarField::ScratchPath => "scratch_path".into(),
        SidecarField::ScratchSizeLimit => "scratch_size_limit".into(),
        SidecarField::Purpose => "purpose".into(),
        SidecarField::McpPort => "mcp_port".into(),
        SidecarField::McpPath => "mcp_path".into(),
        SidecarField::Files => "files".into(),
        SidecarField::FilePath(row) => format!("file_path{row}"),
        SidecarField::FileMount(row) => format!("file_mount{row}"),
    }
}

/// What the form is rendered from.
pub(super) struct Form<'a> {
    pub action: &'a str,
    /// The label of the button that ends the form on a phone.
    pub submit: &'a str,
    pub values: &'a Values,
    pub errors: &'a FormErrors,
    /// `sandbox.sidecarDefaultResources`, the placeholders of the resource fields.
    pub defaults: &'a SandboxResources,
    /// The hidden paths of the project.
    pub hidden_globs: &'a [String],
}

/// A monospace input below its label.
struct Input<'a> {
    label: &'a str,
    name: &'a str,
    value: &'a str,
    placeholder: Option<&'a str>,
    hint: Option<&'a str>,
}

const INPUT_EXTRA: &str = "font-mono aria-[invalid=true]:border-failed";

fn input(spec: &Input<'_>, errors: &FormErrors) -> Markup {
    let Input {
        label,
        name,
        value,
        placeholder,
        hint,
    } = *spec;
    field(
        label,
        name,
        errors,
        hint,
        html! {
            input id=(name) name=(name) type="text" value=(value) placeholder=[placeholder] class={(INPUT_CLASS) " " (INPUT_EXTRA)}
                aria-invalid=[invalid(name, errors)] aria-describedby=[described_by(name, hint.is_some(), errors)];
        },
    )
}

/// A textarea below its label; `on_input` is the Alpine binding of its input event.
fn textarea(spec: &Input<'_>, rows: u8, on_input: Option<&str>, errors: &FormErrors) -> Markup {
    let Input {
        label,
        name,
        value,
        placeholder,
        hint,
    } = *spec;
    field(
        label,
        name,
        errors,
        hint,
        html! {
            textarea id=(name) name=(name) rows=(rows) placeholder=[placeholder] "x-on:input"=[on_input]
                class={(INPUT_CLASS) " " (INPUT_EXTRA)}
                aria-invalid=[invalid(name, errors)] aria-describedby=[described_by(name, hint.is_some(), errors)] { (value) }
        },
    )
}

fn pair(left: Markup, right: Markup) -> Markup {
    html! { div class="grid grid-cols-1 gap-4 md:grid-cols-2" { (left) (right) } }
}

pub(super) fn sidecar_form(form: &Form<'_>) -> Markup {
    let values = form.values;
    let state = serde_json::json!({
        "probe": values.probe,
        "mcp": values.mcp,
        "name": values.name,
        "n": values.purpose.chars().count(),
    });
    html! {
        form id=(Region::Form.id()) class="rounded-xl border border-border bg-panel p-4 md:p-6" hx-post=(form.action)
            hx-target=(Region::Form.selector()) hx-swap="outerHTML" x-data=(state.to_string()) {
            div class="max-w-[552px] space-y-6" {
                (form_error(form.errors))
                (form_group("Container", container(form)))
                (form_group("Network", input(&Input {
                    label: "Ports",
                    name: "ports",
                    value: &values.ports,
                    placeholder: None,
                    hint: Some("TCP ports, comma-separated, up to 8, unique across this project's sidecars. Listen on all interfaces (0.0.0.0): the start probe connects to the pod IP."),
                }, form.errors)))
                (form_group("Resources", resources(form)))
                (form_group("Start", start(form)))
                (form_group("Files", files(form)))
                (form_group("Agent", agent(form)))
                button type="submit" class={(action_class(ButtonKind::Primary)) " w-full md:hidden"} { (form.submit) }
            }
        }
    }
}

fn container(form: &Form<'_>) -> Markup {
    let (values, errors) = (form.values, form.errors);
    let image = &values.image;
    html! {
        div class="space-y-4" {
            (field("Name", "name", errors, Some("Container name and MCP server name. Lowercase letters, digits and hyphens, up to 40 characters."), html! {
                input id="name" name="name" type="text" value=(values.name) x-model="name" class={(INPUT_CLASS) " aria-[invalid=true]:border-failed"}
                    aria-invalid=[invalid("name", errors)] aria-describedby=[described_by("name", true, errors)];
            }))
            (input(&Input { label: "Image", name: "image", value: image, placeholder: None, hint: None }, errors))
            @if !image.is_empty() && !image.contains("@sha256:") {
                p class=(WARNING_CLASS) { "Pin a digest (" (image) "@sha256:…) so every run uses the same image." }
            }
            (textarea(&Input {
                label: "Command",
                name: "command",
                value: &values.command,
                placeholder: Some("Image entrypoint"),
                hint: Some("Optional. One part per line; replaces the image's entrypoint."),
            }, 2, None, errors))
            (textarea(&Input {
                label: "Arguments",
                name: "args",
                value: &values.args,
                placeholder: None,
                hint: Some("One argument per line. $(NAME) expands a variable of the container."),
            }, 4, None, errors))
            (environment(form))
        }
    }
}

fn environment(form: &Form<'_>) -> Markup {
    html! {
        div class="space-y-2" {
            p class="text-meta font-medium text-muted" { "Environment" }
            div x-ref="env" class="space-y-2" {
                p class="hidden text-sm text-muted only:block" { "No variables. The proxy variables are set by Dark Factory." }
                @for (row, variable) in form.values.env.iter().enumerate() {
                    (env_row(variable, form.errors.get(&format!("env{row}"))))
                }
            }
            template x-ref="envRow" {
                (env_row(&SidecarEnvVar { name: String::new(), value: String::new() }, None))
            }
            (add_button("Add variable", "env"))
            p class=(WARNING_CLASS) { "Values are stored and shown as plain text. Use development values only, never secrets." }
        }
    }
}

/// The button that appends a copy of the template `<list>Row` to the rows `list`.
fn add_button(label: &str, list: &str) -> Markup {
    html! {
        button type="button" class=(action_class(ButtonKind::Secondary))
            "x-on:click"={"$refs." (list) ".append($refs." (list) "Row.content.cloneNode(true))"} { (label) }
    }
}

fn remove_button(label: &str) -> Markup {
    html! {
        button type="button" class=(ICON_BUTTON_CLASS) aria-label=(label) "x-on:click"="$el.closest('[data-row]').remove()" { (icon(Icon::Close)) }
    }
}

fn env_row(variable: &SidecarEnvVar, error: Option<&str>) -> Markup {
    let class = format!("{INPUT_CLASS} {INPUT_EXTRA}");
    let invalid = error.map(|_| "true");
    html! {
        div data-row {
            div class="flex items-center gap-2" {
                input type="text" name="env_name" aria-label="Variable name" placeholder="NAME" value=(variable.name) class=(class) aria-invalid=[invalid];
                input type="text" name="env_value" aria-label="Variable value" placeholder="value" value=(variable.value) class=(class);
                (remove_button("Remove variable"))
            }
            (field_error(error))
        }
    }
}

fn resources(form: &Form<'_>) -> Markup {
    let (values, errors) = (form.values, form.errors);
    html! {
        div class="space-y-4" {
            p class="text-sm text-muted" { "Empty fields use the instance defaults, shown as placeholders. A browser needs about 2Gi." }
            @for ((resource, suffix, label), (request, limit)) in RESOURCES.iter().zip(values.requests.iter().zip(&values.limits)) {
                @let default = |values: &std::collections::BTreeMap<String, String>| {
                    values.get(*resource).cloned().unwrap_or_else(|| "Not set".to_owned())
                };
                @let request_field = input(&Input {
                    label: &format!("{label} request"),
                    name: &format!("request_{suffix}"),
                    value: request,
                    placeholder: Some(&default(&form.defaults.requests)),
                    hint: None,
                }, errors);
                @if *resource == "ephemeral-storage" {
                    // No ephemeral storage limit: the kubelet applies the sum of these limits
                    // to the whole pod. A sidecar limits its scratch directory instead.
                    (pair(request_field, html! {}))
                } @else {
                    (pair(request_field, input(&Input {
                        label: &format!("{label} limit"),
                        name: &format!("limit_{suffix}"),
                        value: limit,
                        placeholder: Some(&default(&form.defaults.limits)),
                        hint: None,
                    }, errors)))
                }
            }
        }
    }
}

fn start(form: &Form<'_>) -> Markup {
    let (values, errors) = (form.values, form.errors);
    html! {
        div class="space-y-4" {
            (pair(
                field("Start probe", "start_probe", errors, None, html! {
                    div class="relative" {
                        select id="start_probe" name="start_probe" x-model="probe" class={(INPUT_CLASS) " " (SELECT_CLASS)}
                            aria-invalid=[invalid("start_probe", errors)] aria-describedby=[described_by("start_probe", false, errors)] {
                            @for (value, text) in [("tcp", "TCP"), ("http", "HTTP"), ("none", "None")] {
                                option value=(value) selected[values.probe == value] { (text) }
                            }
                        }
                        (select_chevron())
                    }
                }),
                html! {
                    div "x-show"="probe !== 'none'" {
                        (input(&Input { label: "Probe port", name: "probe_port", value: &values.probe_port, placeholder: Some("MCP or first port"), hint: None }, errors))
                    }
                },
            ))
            div "x-show"="probe === 'http'" x-cloak[values.probe != "http"] {
                (input(&Input { label: "Probe path", name: "probe_path", value: &values.probe_path, placeholder: Some("/"), hint: None }, errors))
            }
            (input(&Input {
                label: "Start timeout (seconds)",
                name: "start_timeout",
                value: &values.start_timeout,
                placeholder: None,
                hint: Some("10 to 300. The agent starts after the probe passed."),
            }, errors))
            (pair(
                input(&Input {
                    label: "Scratch path",
                    name: "scratch_path",
                    value: &values.scratch_path,
                    placeholder: None,
                    hint: Some("Optional. An empty directory, writable by user 1000, mounted here at every run start."),
                }, errors),
                input(&Input {
                    label: "Scratch size limit",
                    name: "scratch_size_limit",
                    value: &values.scratch_size_limit,
                    placeholder: Some("Not set"),
                    hint: Some("Optional. A run ends when the scratch directory grows above it."),
                }, errors),
            ))
        }
    }
}

fn files(form: &Form<'_>) -> Markup {
    html! {
        div class="space-y-2" {
            p class="text-sm text-muted" { "Files from the repository, read from the base branch when a run starts and mounted read-only. Configuration only, never secrets. Up to 10 entries." }
            (field_error(form.errors.get("files")))
            div x-ref="files" class="space-y-2" {
                p class="hidden text-sm text-muted only:block" { "No files." }
                @for (row, entry) in form.values.files.iter().enumerate() {
                    (file_row(entry, form, Some(row)))
                }
            }
            template x-ref="filesRow" {
                (file_row(&SidecarFileEntry { path: String::new(), mount: String::new(), executable: false }, form, None))
            }
            (add_button("Add file", "files"))
        }
    }
}

/// One file entry; `row` is its place in the stored values, `None` for the template.
fn file_row(entry: &SidecarFileEntry, form: &Form<'_>, row: Option<usize>) -> Markup {
    let class = format!("{INPUT_CLASS} {INPUT_EXTRA}");
    let error = |name: &str| row.and_then(|row| form.errors.get(&format!("{name}{row}")));
    let (path_error, mount_error) = (error("file_path"), error("file_mount"));
    let hidden = form.hidden_globs.iter().find(|glob| {
        !entry.path.is_empty()
            && hidden_glob(glob).is_ok_and(|glob| glob.compile_matcher().is_match(&entry.path))
    });
    html! {
        div data-row class="space-y-1" {
            div class="flex flex-wrap items-center gap-2" {
                span class="w-full md:w-[150px]" {
                    input type="text" name="file_path" aria-label="Repository path" placeholder="Repository path" value=(entry.path) class=(class) aria-invalid=[path_error.map(|_| "true")];
                }
                span class="w-full md:w-[236px]" {
                    input type="text" name="file_mount" aria-label="Mount path" placeholder="Mount path" value=(entry.mount) class=(class) aria-invalid=[mount_error.map(|_| "true")];
                }
                label class="flex min-h-11 items-center gap-1.5 text-sm lg:min-h-9" {
                    input type="checkbox" name="file_executable" checked[entry.executable] class=(CHECKBOX_CLASS);
                    "Executable"
                }
                (remove_button("Remove file"))
            }
            (field_error(path_error))
            (field_error(mount_error))
            @if let Some(glob) = hidden {
                p class=(WARNING_CLASS) { (entry.path) " matches the hidden path " (glob) " of this project. Runs with this sidecar fail until one of them changes." }
            }
        }
    }
}

fn checkbox(name: &str, label: &str, checked: bool, model: Option<&str>) -> Markup {
    html! {
        label class="flex min-h-11 items-center gap-2 text-sm font-medium lg:min-h-9" {
            input type="checkbox" name=(name) checked[checked] x-model=[model] class=(CHECKBOX_CLASS);
            (label)
        }
    }
}

fn agent(form: &Form<'_>) -> Markup {
    let (values, errors) = (form.values, form.errors);
    let count = values.purpose.chars().count();
    html! {
        div class="space-y-4" {
            div {
                (textarea(&Input {
                    label: "Purpose",
                    name: "purpose",
                    value: &values.purpose,
                    placeholder: None,
                    hint: Some("Shown to the agent in the run instructions."),
                }, 3, Some("n = $event.target.value.length"), errors))
                p class="mt-1 text-right text-xs text-faint" { span x-text="n" { (count) } " / " (PURPOSE_MAX_CHARS) }
            }
            (checkbox("mcp", "MCP server", values.mcp, Some("mcp")))
            div "x-show"="mcp" x-cloak[!values.mcp] class="space-y-2" {
                (pair(
                    input(&Input { label: "MCP port", name: "mcp_port", value: &values.mcp_port, placeholder: None, hint: None }, errors),
                    input(&Input { label: "MCP path", name: "mcp_path", value: &values.mcp_path, placeholder: Some("/mcp"), hint: None }, errors),
                ))
                p class="text-xs text-faint" {
                    "Registered as MCP server " span x-text="name" { (values.name) } " in every task run (Streamable HTTP)."
                }
            }
            div {
                (checkbox("shared_dir", "Shared directory", values.shared_dir, None))
                p class="text-xs text-faint" { "Mounts /var/factory/shared, which the agent reads and writes too. Files in it can become artifacts." }
            }
        }
    }
}
