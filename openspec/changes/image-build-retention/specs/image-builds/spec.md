## ADDED Requirements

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
The control plane SHALL delete an image by its digest with the registry's OCI distribution API, on the registry and repository of the build's recorded image name, authenticated with the push Secret's credential for that registry. An answer that the delete is not supported (405, error code `UNSUPPORTED`) SHALL be recorded once and not retried. A 404 SHALL count as deleted. Other answers SHALL record nothing and be retried in the next scan.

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

## MODIFIED Requirements

### Requirement: Startup verification of the build namespace
When image builds are enabled, the control plane SHALL verify at startup that the build namespace exists and that it may create, get, list, watch and delete pods, get pod logs, create and delete ConfigMaps, list and watch events, and get the push Secret there, and SHALL refuse to start with a message naming each missing item. It SHALL never create the namespace.

#### Scenario: Missing log permission
- **WHEN** image builds are enabled and the control plane may not get `pods/log` in the build namespace
- **THEN** it exits non-zero naming that permission

#### Scenario: Missing push Secret permission
- **WHEN** image builds are enabled and the control plane may not get the push Secret `df-push` in the build namespace
- **THEN** it exits non-zero naming `get secrets/df-push`

### Requirement: Builder without credentials
The builder SHALL receive only the build context and SHALL write the image as an image tarball in the format `docker save` writes. Of the build pod's containers, only the pusher, which starts after the builder succeeded, SHALL receive the push Secret. The build SHALL succeed when the pusher reports the pushed digest.

#### Scenario: Builder environment
- **WHEN** a build pod is inspected
- **THEN** the builder container mounts no Secret and has no service account token, and the pusher container mounts the push Secret

#### Scenario: Builder fails
- **WHEN** a `RUN` step of the Containerfile fails
- **THEN** the pusher doesn't start and the build fails
