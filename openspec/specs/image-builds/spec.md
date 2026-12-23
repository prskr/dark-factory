# image-builds Specification

## Purpose

Build a project image from the `.dark-factory/` directory of its repository on a human's request, push it to the operator's registry, keep the build's logs, and decide from the project's builds whether its runs may start and with which image.

## Requirements

### Requirement: Feature enablement
Image builds SHALL be offered only when the instance configuration section `imageBuild` sets namespace, registry prefix, push Secret name, builder image and pusher image. Otherwise the project form SHALL NOT offer "Build from repository" and SHALL name the missing keys to board members in a hint below the image choices: "Build from repository is not available: the instance configuration lacks <keys>." The push Secret's existence SHALL NOT be checked.

#### Scenario: Incomplete configuration
- **WHEN** `imageBuild` sets everything but the push Secret name
- **THEN** the project form offers no "Build from repository" and shows "Build from repository is not available: the instance configuration lacks imageBuild.pushSecret."

#### Scenario: Missing push Secret
- **WHEN** the configured push Secret doesn't exist and a build's pod is created
- **THEN** no container of the pod starts and the build fails with a reason naming the missing Secret, before its deadline

### Requirement: Startup verification of the build namespace
When image builds are enabled, the control plane SHALL verify at startup that the build namespace exists and that it may create, get, list, watch and delete pods, get pod logs, create and delete ConfigMaps, list and watch events, and get the push Secret there, and SHALL refuse to start with a message naming each missing item. It SHALL never create the namespace.

#### Scenario: Missing log permission
- **WHEN** image builds are enabled and the control plane may not get `pods/log` in the build namespace
- **THEN** it exits non-zero naming that permission

#### Scenario: Missing push Secret permission
- **WHEN** image builds are enabled and the control plane may not get the push Secret `df-push` in the build namespace
- **THEN** it exits non-zero naming `get secrets/df-push`

### Requirement: Starting a build
A board member who may edit a project SHALL be able to start a build of a project that builds its image, with "Build image". Switching a project to "Build from repository" SHALL start a build. Each build SHALL get the next build number of its project and SHALL record who started it and the commit of the base branch it reads.

#### Scenario: Switching to build
- **WHEN** a board member switches project `DF` to "Build from repository" and saves
- **THEN** build 1 of `DF` starts at the base branch's current commit

#### Scenario: New image build of an unchanged context
- **WHEN** a board member presses "Build image" and `.dark-factory/` is unchanged since build 3
- **THEN** build 4 starts and produces a new image tag with the same context hash

### Requirement: Build context
A build SHALL read every file under `.dark-factory/` at its commit. It SHALL fail before a pod is created when `.dark-factory/Containerfile` is missing, the directory holds more than 200 entries or more than 900 KiB of file content, it contains a symlink or submodule, or the forge doesn't support repository reads. The failure reason SHALL be shown on the build page as a danger notice "Failed: <reason>" above the build's details.

#### Scenario: Missing Containerfile
- **WHEN** a build starts at commit `9e3d1aa` and `.dark-factory/` has no `Containerfile`
- **THEN** the build fails with the reason ".dark-factory/Containerfile is missing at commit 9e3d1aa." and no pod is created, and its build page shows Context hash "Not computed", Image "Not built", Digest "Not pushed" and the log as "No output: the build failed before its pod started."

#### Scenario: Symlink in the context
- **WHEN** `.dark-factory/` contains a symlink
- **THEN** the build fails naming the symlink's path

#### Scenario: Context too large
- **WHEN** the files under `.dark-factory/` total 2 MiB
- **THEN** the build fails naming the 900 KiB limit

### Requirement: Image name
A build SHALL push the image `<registry prefix>/<project key in lower case>:<context hash>-<build number>`. The context hash SHALL be the hex SHA-256 over the lines `<path>\0<blob SHA>\n` of all context files, sorted by path.

#### Scenario: Changed file
- **WHEN** a dependency version in `.dark-factory/Containerfile` changes between build 2 and build 3
- **THEN** build 3's tag has a different context hash than build 2's

#### Scenario: Renamed file
- **WHEN** `.dark-factory/a.sh` is renamed to `.dark-factory/b.sh` without content change
- **THEN** the context hash changes

### Requirement: Builder without credentials
The builder SHALL receive only the build context and SHALL write the image as an image tarball in the format `docker save` writes. Of the build pod's containers, only the pusher, which starts after the builder succeeded, SHALL receive the push Secret. The build SHALL succeed when the pusher reports the pushed digest.

#### Scenario: Builder environment
- **WHEN** a build pod is inspected
- **THEN** the builder container mounts no Secret and has no service account token, and the pusher container mounts the push Secret

#### Scenario: Builder fails
- **WHEN** a `RUN` step of the Containerfile fails
- **THEN** the pusher doesn't start and the build fails

### Requirement: Build pod placement
A build pod SHALL carry `imageBuild.nodeSelector` (default none) and `imageBuild.tolerations` (default none), checked at startup like `sandbox.nodeSelector` and `sandbox.tolerations`. The default builder SHALL set the build arguments `TARGETARCH`, `TARGETOS` and `TARGETPLATFORM` from the node it runs on.

#### Scenario: Builds pinned to the sandbox architecture
- **WHEN** `imageBuild.nodeSelector` is `{kubernetes.io/arch: amd64}` and a build starts
- **THEN** its pod has that node selector, and `TARGETARCH` in the Containerfile is `amd64`

#### Scenario: Invalid toleration
- **WHEN** an `imageBuild.tolerations` entry has an empty key and operator `Equal`
- **THEN** the control plane refuses to start with an error naming `imageBuild.tolerations`

### Requirement: Build deadline
A build SHALL fail when it runs longer than `imageBuild.deadlineSeconds` (default 1800).

#### Scenario: Slow build
- **WHEN** a build is still running after 30 minutes with default settings
- **THEN** its pod is stopped and the build fails with reason "deadline exceeded"

### Requirement: Build concurrency
Starting a build of a project SHALL cancel that project's running build. With `imageBuild.maxConcurrent` set, at most that many builds SHALL run at a time across projects; further builds SHALL wait as `queued` and start in order.

#### Scenario: Newer build replaces running build
- **WHEN** build 5 of `DF` is running and a board member starts build 6
- **THEN** build 5 is cancelled and build 6 starts

#### Scenario: Instance limit
- **WHEN** `maxConcurrent` is 2, two builds of other projects run and build 1 of `DF` is started
- **THEN** build 1 is `queued` until one of the running builds ends

### Requirement: Cancelling a build
A board member who may edit a project SHALL be able to cancel its queued or running build. Cancelling SHALL delete the build's pod and context, keep its logs and mark the build `cancelled`.

#### Scenario: Cancel a running build
- **WHEN** a board member cancels running build 4 of `DF`
- **THEN** its pod is deleted and the build is `cancelled` with its logs so far

#### Scenario: Pod created after the cancel
- **WHEN** build 4 of `DF` is cancelled while its pod is being created, and the replica creating it stops before checking the build again
- **THEN** the pod is deleted within one scheduler tick

### Requirement: Build logs
The control plane SHALL store the output of builder and pusher for each build, in order, while it runs, keeping at most the last 10 MiB. A build page (`/projects/<key>/builds/<number>`) SHALL show "Build #<number>", details with the state badge, "Cancel" while queued or running and the rows Commit, Context hash, Image, Digest and Started, and the log under "Log" with a "Live" badge while the build runs, appending new log output live.

#### Scenario: Live log
- **WHEN** a board member opens the page of running build 3 of `DF`, started by Jane Doe at commit `4f1c2ab` of `main`
- **THEN** it shows Commit "4f1c2ab on main", Digest "Not pushed yet", Started "<time> by Jane Doe · running for <duration>", and new builder output appears without a reload

### Requirement: Build log view
The build log SHALL be monospace with escape codes removed, with a line-number gutter counting the stored lines. Each container's output SHALL start with an unnumbered line naming it ("builder", "pusher"). Lines that start a Containerfile instruction (`FROM`, `RUN`, `COPY`, `ADD`, `WORKDIR`, `ENV`, `ARG`, `USER`, `ENTRYPOINT`, `CMD`, `LABEL`, `EXPOSE`, optionally after an `INFO[<n>]` prefix) or with `STEP <n>/<m>` SHALL be semibold. Long lines SHALL scroll sideways inside the log.

#### Scenario: Step lines
- **WHEN** the builder prints `INFO[0011] RUN apt-get update` and `Reading package lists...`
- **THEN** the first line is semibold and the second regular, each with its line number

#### Scenario: Long log
- **WHEN** a build writes 15 MiB of output
- **THEN** the stored log holds the last 10 MiB and starts with "Earlier output dropped: 5.0 MiB. The log keeps the last 10 MiB."

#### Scenario: Escaped output
- **WHEN** builder output contains HTML
- **THEN** the build page shows it as text

### Requirement: Build page layout
From 1280 px the details SHALL be a column at the right edge that stays in view while the page scrolls, and the log SHALL take the width between the settings sidebar and that column. "Wrap lines" (off by default) SHALL wrap long log lines. While the build runs, "Follow" (on by default) SHALL keep the page at the end of the log; scrolling up SHALL turn it off, scrolling back to the end on again.

#### Scenario: Wrapped lines
- **WHEN** the reader turns on "Wrap lines"
- **THEN** a line longer than the log box wraps instead of scrolling sideways

#### Scenario: Following a running build
- **WHEN** the reader scrolls up in the log of a running build
- **THEN** "Follow" turns off and new lines no longer move the page; scrolling back to the end turns it on again

### Requirement: Project image state
For a project that builds its image, the project image SHALL be the image of its latest successful build, by digest, when its latest build that wasn't cancelled succeeded. While that build is queued or running, failed, or doesn't exist, the project SHALL have no usable image. Cancelled builds SHALL be ignored.

#### Scenario: Failed build after a success
- **WHEN** build 5 of `DF` succeeded and build 6 failed
- **THEN** `DF` has no usable image until a later build succeeds

#### Scenario: Cancelled build after a success
- **WHEN** build 5 of `DF` succeeded and build 6 was cancelled
- **THEN** `DF` uses build 5's image

### Requirement: Build list
While a project uses "Build from repository", the group "Sandbox" of its settings page SHALL show "Builds" below the image choices: the project's builds, newest first, each linking to its build page, and to board members who may edit the project "Build image" next to the heading and "Cancel build" on a queued or running build's row.

#### Scenario: Build list
- **WHEN** a board member opens the settings of a project with builds 1 `succeeded`, 2 `failed` and 3 `running`, started by Jane Doe
- **THEN** the rows show "#3", "#2", "#1" in this order, each with its state badge and "Started <time> by Jane Doe · <duration>", "Cancel build" only on #3 (a queued build reads "Queued <time> by <name>" instead of "Started …"), and below the list "Builds read .dark-factory/ at the base branch. Runs start once the latest build succeeded."

#### Scenario: Build source chosen before saving
- **WHEN** a board member chooses "Build from repository" for project `DF`, which has no builds, and hasn't saved yet
- **THEN** the list shows "No builds yet" and "Saving the project starts build 1."

### Requirement: Build actions are audited
Starting and cancelling a build SHALL write an audit entry with the project, build number and board member.

#### Scenario: Audited start
- **WHEN** a board member starts build 2 of `DF`
- **THEN** an audit entry names the board member, `DF` and build 2

### Requirement: Build retention
Once per hour the control plane SHALL delete the log, and the image if the build recorded a digest, of each finished build (`succeeded`, `failed`, `cancelled`) that finished more than `imageBuild.retentionSeconds` ago (default 604800). It SHALL keep both for the project's latest successful build and its latest finished build, and SHALL never touch a queued, preparing or running build. The build itself SHALL stay in the build list.

#### Scenario: Old failed build
- **WHEN** builds 1 (`succeeded`), 2 (`failed`) and 3 (`succeeded`) of `DF` all finished 8 days ago and the defaults apply
- **THEN** the log and image of build 1 and the log of build 2 are deleted, build 3 keeps both, and the build list still shows #3, #2 and #1

#### Scenario: Latest failure kept
- **WHEN** build 4 of `DF` succeeded 10 days ago and build 5 failed 9 days ago
- **THEN** build 4 keeps log and image as the latest successful build, and build 5 keeps its log as the latest finished build

#### Scenario: Latest cancelled build kept
- **WHEN** build 4 of `DF` succeeded 10 days ago, build 5 failed 9 days ago and build 6 was cancelled 8 days ago
- **THEN** build 4 keeps log and image, build 6 keeps its log as the latest finished build, and build 5's log is deleted

#### Scenario: Within the retention time
- **WHEN** build 6 of `DF` finished 3 days ago and build 7 succeeded after it
- **THEN** build 6 keeps log and image until 7 days after it finished

#### Scenario: Project switched to an image
- **WHEN** `DF` switched from "Build from repository" to "Image", and its latest successful build 8 finished 30 days ago
- **THEN** build 8 keeps log and image

#### Scenario: Active builds untouched
- **WHEN** build 9 of `DF` has been running for 2 hours, build 10 is queued, and the retention time is 1 hour
- **THEN** neither build's log is deleted

#### Scenario: Build without a digest
- **WHEN** build 3 of `DF` was cancelled while its pusher pushed, recorded no digest, and is due
- **THEN** its log is deleted, no delete is sent to the registry, and its page shows no "Deleted on" note

### Requirement: Images in use are kept
Retention SHALL NOT delete a build's image while a run that has not ended has pinned an image of the same repository and digest, through any build, or while a build that is not due (the kept builds and any build still within its retention time) has the same digest. It SHALL delete it in a later scan once neither holds.

#### Scenario: Pinned by a running run
- **WHEN** build 4 of `DF` is due for retention and run 3 of `DF-1`, provisioned with build 4's image, still runs
- **THEN** build 4's log is deleted and its image stays until run 3 has ended

#### Scenario: Same digest as a kept build
- **WHEN** build 4 is due for retention and has the same digest as build 5, the latest successful build
- **THEN** build 4's log is deleted and the image is not deleted

#### Scenario: Same digest pinned through another due build
- **WHEN** builds 4 and 5 of `DF` are due, have the same digest, and run 3 of `DF-1`, provisioned with build 5's image, still runs
- **THEN** neither image is deleted until run 3 has ended

### Requirement: Deleting an image from the registry
The control plane SHALL delete an image by its digest with the registry's OCI distribution API, on the registry and repository of the build's recorded image name, authenticated with the push Secret's credential for that registry. An answer that the delete is not supported (405, error code `UNSUPPORTED`) SHALL be recorded once and not retried. A 200, 202 or 404 SHALL count as deleted. Other answers SHALL record nothing and be retried in the next scan.

#### Scenario: Registry deletes the image
- **WHEN** retention deletes the image `registry.example.org/df/df:ab12…-2` of build 2 of `DF` with digest `sha256:9f…`
- **THEN** `registry.example.org` gets `DELETE /v2/df/df/manifests/sha256:9f…` with the push Secret's credential, and build 2 records the image as deleted

#### Scenario: Registry prefix changed
- **WHEN** build 2's image was pushed to `old.example.org/df/df` and `imageBuild.registryPrefix` is now `new.example.org/df`
- **THEN** the delete is sent to `old.example.org` with the push Secret's credential for `old.example.org`

#### Scenario: Registry without delete support
- **WHEN** the registry answers the delete of build 2's image with 405 Method Not Allowed
- **THEN** build 2 records "Not deleted: 405 Method Not Allowed" and later scans don't send a delete for it again

#### Scenario: Image already gone
- **WHEN** the registry answers the delete of build 2's image with 404
- **THEN** build 2 records the image as deleted

#### Scenario: Registry not reachable
- **WHEN** the registry can't be reached while the scan deletes the images of builds 2 and 3
- **THEN** neither build records anything, the scan sends no further delete, and the next scan tries again

#### Scenario: Credential rejected
- **WHEN** the registry answers 401 to the delete of build 2's image after the push Secret's credential was sent
- **THEN** build 2 records nothing, the control plane logs an error naming the push Secret and the registry host, and the next scan tries again

#### Scenario: No credential for the registry host
- **WHEN** the push Secret has no entry for `registry.example.org`, the host of build 2's image
- **THEN** no delete is sent, build 2 records nothing, the control plane logs an error naming the push Secret and the host, and the next scan tries again

#### Scenario: Push Secret missing
- **WHEN** the push Secret doesn't exist during the scan
- **THEN** no image is deleted, the logs due are deleted, the control plane logs an error naming the Secret, and the next scan tries the images again

### Requirement: Retention on the build page
On the page of a build whose log was deleted, the log section SHALL show "Log deleted on <time>." instead of the log. Its Image row SHALL show "Deleted on <time>" after the image name once the image was deleted, or "Not deleted: <registry error>" after a refusal.

#### Scenario: Deleted log and image
- **WHEN** a board member opens the page of build 2 of `DF`, whose log and image were deleted on 2026-12-20 at 04:05 UTC
- **THEN** the log section shows only "Log deleted on Dec 20 04:05." (no "Wrap lines" switch, no "Earlier output dropped" line) and the Image row shows the image name and, below it, "Deleted on Dec 20 04:05"; the Digest row still shows the digest

#### Scenario: Refused delete
- **WHEN** a board member opens the page of build 2 of `DF`, whose image delete the registry refused with 405
- **THEN** the Image row shows "Not deleted: 405 Method Not Allowed"
