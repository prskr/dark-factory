---
title: Image builds
weight: 6
---

A project can build its project image from the `.dark-factory/` directory of its repository instead
of naming a ready-made image. A board member starts a build, the control plane runs it as a pod in a
**build namespace**, pushes the image to your registry and keeps the logs. Runs of the project start
once the latest build succeeded and use the image by digest.

Image builds are off by default. This page sets them up; the project side is described in
[Project setup](../using/setup.md#project-image).

## What it needs

- A registry that the build pods can push to and the sandbox pods can pull from.
- A **build namespace**. The chart creates it with `buildNamespace.create: true`, otherwise it must
  exist. The control plane never creates it and refuses to start when it is missing.
- A push Secret in that namespace (`kubernetes.io/dockerconfigjson`) with a credential that can push
  to `registryPrefix` and delete manifests there: [retention](#retention) deletes replaced images
  with it. You create it, the chart creates no Secret there. Only the pusher container of a build pod
  mounts it, the builder gets no credentials; the control plane reads it once per scan (one `get`, by
  name) to delete the images.
- A pull Secret for the sandboxes when the registry is private:
  [`sandbox.imagePullSecrets`](private-sandbox-images.md) (the sandbox namespace, not the build
  namespace).

## Set up

1. Create the push Secret in the build namespace. It is read from the terminal so the token stays out
   of the shell history:

   ```sh
   read -rs TOKEN   # paste the push token, then press Enter
   printf '{"auths":{"registry.example.org":{"auth":"%s"}}}' \
     "$(printf '%s:%s' '<user>' "$TOKEN" | base64 | tr -d '\n')" |
     kubectl create secret generic df-push \
       --namespace dark-factory-builds \
       --type=kubernetes.io/dockerconfigjson \
       --from-file=.dockerconfigjson=/dev/stdin
   unset TOKEN
   ```

2. Turn the feature on in the Helm values and upgrade the release:

   ```yaml
   imageBuild:
     enabled: true
     registryPrefix: registry.example.org/df
     pushSecret: df-push
   buildNamespace:
     create: true
     excludedCidrs: [10.0.0.0/8]        # the cluster's pod and service ranges
   sandbox:
     imagePullSecrets:
       - name: corp-mirror              # when the registry is private
   ```

   The chart pins a default builder (a maintained Kaniko fork) and pusher (`crane`) by digest. With
   `imageBuild.enabled: true` the values schema requires `registryPrefix` and `pushSecret`.

3. Open a project, choose **Build from repository** in **Sandbox** and save. That starts build 1.

The control plane checks at startup that the build namespace exists and that it may create, get,
list, watch and delete pods, get pod logs, create and delete ConfigMaps, list and watch events and
get the push Secret (`get secrets/<pushSecret>`, by name) there. A missing item stops the start
with a message that names it. It never checks that the push Secret exists: a build whose pod cannot
mount it fails before its deadline, on the first `FailedMount` event, with a reason that names the
Secret.

## How a build runs

```mermaid
stateDiagram-v2
    [*] --> queued: Build image, or switching to "Build from repository"
    queued --> preparing: a build slot is free
    preparing --> running: context read, pod created
    preparing --> failed: Containerfile missing, context too large, forge cannot read
    running --> succeeded: pusher reports a digest
    running --> failed: builder or pusher fails, deadline, push Secret missing
    queued --> cancelled: Cancel build, or a newer build of the project
    preparing --> cancelled
    running --> cancelled
```

1. **Start.** "Build image" (or switching a project to **Build from repository**) queues the project's
   next build and cancels its queued, preparing or running build.
2. **Prepare.** The control plane reads the base branch's current commit through the project's forge
   plugin, walks `.dark-factory/` at that commit and checks the
   [limits](#the-build-context). It hashes the listing and names the image
   `<registryPrefix>/<project key in lower case>:<context hash>-<build number>`. The context hash is
   the SHA-256 over the lines `<path>\0<blob SHA>\n` of all files, sorted by path.
3. **Run.** One pod `build-<key>-<number>` in the build namespace. The context is a ConfigMap the pod
   owns. The **builder** init container writes the image as an image tarball (the format of
   `docker save`) to a shared `emptyDir`; the **pusher** starts after it succeeded, mounts the push
   Secret and pushes the tarball. The build succeeds when the pusher exits with 0 and its
   termination message holds `<image>@sha256:<digest>`.
4. **End.** The control plane stores the output of both containers, deletes the pod after it read
   both logs and keeps the build's row and log (until [retention](#retention) deletes the log;
   the row stays).

The image gets the architecture of the node the pod runs on: the default builder sets the build
arguments `TARGETARCH`, `TARGETOS` and `TARGETPLATFORM` from it. In a cluster with nodes of several
architectures, pin build pods to the architecture of the sandbox nodes with
`imageBuild.nodeSelector: {kubernetes.io/arch: amd64}`, and add `imageBuild.tolerations` when those
nodes are tainted.

A pod runs until `imageBuild.deadlineSeconds` (default 1800) and then fails with "deadline
exceeded". A cancelled build's pod is deleted within one scheduler tick (default 5 s). Builds of
different projects run in parallel; `imageBuild.maxConcurrent` limits them across the instance, the
others wait as `queued` and start in order.

Any replica of the control plane can serve a build: state lives in PostgreSQL, one replica follows
the logs (an advisory lock per build) and another takes over when it is gone. The new follower reads
the container's log from its start again and replaces what was stored, so the log is complete
again within the log retention of the container (the kubelet's).

## The build context

The context is every file under `.dark-factory/` at the commit of the base branch. A build fails
before a pod exists, with the reason on the build page, when

- `.dark-factory/Containerfile` is missing,
- the directory holds more than **200 entries** (files and directories) or more than **900 KiB** of
  file content (a ConfigMap holds 1 MiB),
- it contains a symlink or a submodule,
- the forge plugin of the project cannot read repository contents.

The forge reads expose no file modes: every file is `0644`. Set modes in the Containerfile with
`COPY --chmod=0755 …`.

A new image build of an unchanged context is allowed ("Build image" while nothing changed) and
produces a new tag with the same context hash and the next build number: unpinned dependencies can
change the image, and a failing image build blocks runs visibly instead of letting the image drift.

## Runs wait for the image

A project that builds its image starts runs only while its latest build that was not cancelled has
succeeded. While that build is queued, preparing, running or failed, or when there is none, the
project's tasks stay `queued` and the task details say why ("Waits for a successful image build of
DF. Build #2 failed."). Started runs are not affected. A run uses the image of build N **by digest**
(`<image>@sha256:<digest>`), pinned when it is provisioned: a newer build does not change a run that
exists.

Cancelled builds are ignored: build 5 succeeded and build 6 was cancelled, the project keeps
build 5's image. Switching a project away from **Build from repository** cancels its running build
and keeps its build history.

## Retention

Once per hour the leader scans the finished builds and deletes what they no longer need:

- The stored log of every build that finished more than `imageBuild.retentionSeconds` ago (default
  604800, seven days), except the project's latest succeeded build and its latest finished build.
  Queued, preparing and running builds are never touched, and the build itself stays in the build
  list.
- The image of such a build, but only when the build recorded a digest. The control plane reads the
  push Secret once per scan and deletes the manifest by digest, on the registry and in the repository
  of the build's recorded image name, with the push Secret's credential for that host — a changed
  `registryPrefix` does not matter. The credential is the `auths` entry for the host, also when its
  key is written with a scheme: `auth` (base64 `user:password`) or `username`/`password` are read,
  and an entry with only an `identitytoken` counts as no credential. An image stays while a run that
  has not ended pins the same repository and digest (through any build, with a tagged or a
  digest-only reference) or a build that is not due — the kept builds and any build still within
  its retention time — has the same digest; a later scan deletes it, subject to the limit of 50
  deletes per scan and the registry's answer.

The registry's answer decides what is recorded on the build: a deleted or already gone image (202,
200, 404) counts as deleted; a refusal (405, or an error code `UNSUPPORTED` on a 4xx answer) is
recorded once as the delete error and never retried; an unreachable registry, a rejected credential
(401, or a 403 `DENIED` — the credential lacks the delete right) or a push Secret without an entry
for the host records nothing, is logged with the Secret and the host, and is tried again at the next
scan. A scan sends at most 50 image deletes, so a large backlog spreads over hours. The blobs stay in
the registry until its garbage collection.

The delete uses the registry's OCI distribution API (`DELETE /v2/<repository>/manifests/<digest>`),
verified against registry:2 and Zot; how GHCR and Docker Hub answer it is unverified (backlog DF-219).
A registry served only over plain `http` is not supported: its deletes fail at every scan and the
control plane logs it. With token auth the Basic credential goes to the `https` token realm the
registry names, so it never leaves TLS. The repository is `<registryPrefix>/<project key>`, which only
Dark Factory pushes to — the prefix belongs to Dark Factory — and a manifest delete by digest removes
every tag of that digest in the repository. The in-use check compares repository and digest, so a
project with the image source **Image** whose reference names a digest Dark Factory built is not
protected by it.

The build page shows what retention deleted. The log section reads `Log deleted on <time>.` instead
of the log, without the "Wrap lines" switch and the dropped-output note. The Image row keeps the
image name and shows `Deleted on <time>` below it, or `Not deleted: <error>` with the registry's
refusal; a build without a recorded digest shows no note. The Digest row stays.

## Security

A build runs the repository's own Containerfile, so treat it like code from the repository:

- The builder gets only the context. It mounts no Secret and no service account token.
- Only a board member starts a build, never an agent or a push.
- An agent can change `.dark-factory/Containerfile` only through a push. `.dark-factory/**` is a
  **protected path** (default mode *approval*): a human approves the push and reviews the pull
  request, then starts a build after the merge. See [Git proxy](../security/git-proxy.md#push-checks).
- The build pods run in the build namespace with Pod Security `baseline` and a NetworkPolicy: no
  ingress, egress to DNS, to the internet and to `buildNamespace.clusterTargets`. The ranges in
  `buildNamespace.excludedCidrs` and the link-local ranges (`169.254.0.0/16`, `fe80::/10`, the
  cloud metadata endpoint) are blocked. `RUN` steps can still reach any public host: the builder
  has no credentials worth stealing, but it does have a route out.
- The control plane may `get` the push Secret in the build namespace, by name only (`resourceNames`):
  retention reads the push credential once per scan, holds it in memory and never logs it, and uses
  it only to delete the manifests of digests its builds recorded. It has no access to any other
  Secret there.

## Reference

### Helm values

| Value | Default | Effect |
| --- | --- | --- |
| `imageBuild.enabled` | `false` | Turns the feature on. The project form then offers **Build from repository**; the chart renders the NetworkPolicy and RBAC of the build namespace and the `imageBuild` section of the instance config. |
| `imageBuild.registryPrefix` | none, required | Registry path the images are pushed under. |
| `imageBuild.pushSecret` | none, required | Name of the push Secret in the build namespace. |
| `imageBuild.retentionSeconds` | `604800` | Seconds a finished build keeps its log and image before [retention](#retention) deletes them; at least 3600. |
| `imageBuild.builder.image` | Kaniko fork by digest | Image of the builder init container. |
| `imageBuild.builder.args` | `[]` | Arguments of the builder; empty: the Kaniko arguments below. |
| `imageBuild.pusher.image` | `crane` by digest | Image of the pusher container. |
| `imageBuild.pusher.args` | `[]` | Arguments of the pusher; empty: `push $(DF_OUTPUT) $(DF_IMAGE_REF) --image-refs /dev/termination-log`. |
| `imageBuild.deadlineSeconds` | `1800` | Longest run of a build pod. |
| `imageBuild.maxConcurrent` | unset | Builds at the same time across projects; unset: no limit. |
| `imageBuild.resources` | `{}` | `requests` and `limits` of both containers. |
| `imageBuild.nodeSelector` | `{}` | Node labels a build pod must match, as `sandbox.nodeSelector`. |
| `imageBuild.tolerations` | `[]` | Taints a build pod tolerates, as `sandbox.tolerations`. |
| `buildNamespace.create` | `false` | Create the namespace (`baseline`). |
| `buildNamespace.name` | `dark-factory-builds` | The build namespace (`imageBuild.namespace` of the instance config). Not the release namespace and not the sandbox namespace. |
| `buildNamespace.excludedCidrs` | `[]` | Pod and service ranges build pods may not reach. |
| `buildNamespace.clusterTargets` | `[]` | In-cluster destinations build pods may reach, for example `{ namespace: registry, podSelector: { app: registry }, ports: [5000] }` or `{ cidr: 10.96.40.0/24, ports: [5000] }`. |
| `sandbox.defaultImage` | unset | Image of projects that use **Instance default**. |

### Instance configuration

The chart renders the section `imageBuild` of the instance config; operators who do not use the
chart write it themselves. The feature is on when `namespace`, `registryPrefix`, `pushSecret`,
`builder.image` and `pusher.image` are set. Otherwise the project form hides **Build from
repository** and says which keys are missing.

| Key | Default | Effect |
| --- | --- | --- |
| `imageBuild.namespace` | none | Build namespace. |
| `imageBuild.registryPrefix` | none | Registry path of the images, lower case, no trailing `/`. |
| `imageBuild.pushSecret` | none | Name of the push Secret. |
| `imageBuild.builder.image`, `.args` | none; Kaniko arguments | Builder container. |
| `imageBuild.pusher.image`, `.args` | none; `crane push` arguments | Pusher container. |
| `imageBuild.deadlineSeconds` | `1800` | Longest run of a pod, at least 1. |
| `imageBuild.retentionSeconds` | `604800` | Seconds a finished build keeps its log and image before build retention deletes them, at least 3600. |
| `imageBuild.maxConcurrent` | unset | At most this many builds at a time, at least 1. |
| `imageBuild.resources` | none | Requests and limits of both containers. |
| `imageBuild.nodeSelector` | none | Node labels of the build pods; checked like `sandbox.nodeSelector`. |
| `imageBuild.tolerations` | none | Tolerations of the build pods; checked like `sandbox.tolerations`. |
| `sandbox.defaultImage` | unset | Image for projects on **Instance default**. A blank value counts as unset. |

### Builder and pusher

The container arguments use Kubernetes' `$(VAR)` expansion of these variables, so a different
builder or pusher is configuration, not code:

| Variable | Builder | Pusher | Value |
| --- | --- | --- | --- |
| `DF_CONTEXT_DIR` | yes | no | `/kaniko/buildcontext`, the context, read-only |
| `DF_CONTAINERFILE` | yes | no | `/kaniko/buildcontext/Containerfile` |
| `DF_OUTPUT` | yes | yes | `/kaniko/output/image.tar`, the image tarball |
| `DF_IMAGE_REF` | yes | yes | the image to push |
| `DOCKER_CONFIG` | no | yes | `/docker`, holds `config.json` from the push Secret |

The default builder arguments are `--context=dir://$(DF_CONTEXT_DIR)
--dockerfile=$(DF_CONTAINERFILE) --no-push --tar-path=$(DF_OUTPUT) --destination=$(DF_IMAGE_REF)`.
A builder must write a `docker save` style tarball (Kaniko's `--tar-path` does; a builder that writes
OCI archives needs a matching pusher argument). The pusher writes `<image>@sha256:<digest>` to
`/dev/termination-log`.

Both mounts of the builder sit below `/kaniko`. Kaniko runs `RUN` steps in its own filesystem and
leaves that directory out of the image, so a Containerfile can use any other path, `/workspace`
included. A different builder that runs steps the same way needs the same property.

### Permissions in the build namespace

The chart grants the control plane, in the build namespace, `pods` create, get, list, watch and delete,
`pods/log` get, `configmaps` create, get and delete, `events` get, list and watch, `secrets` get
limited by `resourceNames` to the push Secret, and `get` on the namespace itself (a ClusterRole). It
grants no access to other Secrets, `pods/exec` or `pods/attach`.

## Troubleshooting

| Symptom | Cause |
| --- | --- |
| The control plane exits at startup naming a build namespace permission | The Role of the chart is missing or another RBAC is in the way; check `imageBuild.enabled` and `buildNamespace.name`. |
| "Build from repository" is missing in the form | The instance configuration lacks keys; the form names them below the choices. |
| A build fails with "The push Secret … cannot be mounted" | The Secret does not exist in the build namespace; create it and press **Build image**. |
| A build fails with "deadline exceeded" | Raise `imageBuild.deadlineSeconds` or shrink the build. |
| A build fails with a reason naming the forge | The project's forge plugin has no `contents` capability or the credential cannot read the repository. |
| Tasks stay queued with "Waits for a successful image build" | The latest build did not succeed; open the build page. |
| The pusher fails with `403 Forbidden: Access denied` (`server: envoy`) on `GET /v2/` | The registry runs in the cluster behind a Cilium Gateway or Ingress. Cilium's Envoy checks the build pod's egress against the registry's pods behind it, which `excludedCidrs` blocks. Add those pods to `buildNamespace.clusterTargets` (their namespace and labels, the pods' ports, not the Gateway's). |
| Sandboxes cannot pull the built image | The registry is private: set [`sandbox.imagePullSecrets`](private-sandbox-images.md). |
