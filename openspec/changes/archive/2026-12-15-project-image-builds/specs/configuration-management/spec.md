## MODIFIED Requirements

### Requirement: Projects
Board members SHALL list, create and edit projects with name, key, repository URL (HTTPS), optional issue tracker URL, project image source (see "Project image source"), optional adapter command, base branch, forge credential reference and the branch settings (see "Project branch settings"). The key SHALL be set at creation and be immutable; the edit form SHALL show it read-only. An adapter command replaces the instance's harness image and adapter for the project's runs.

#### Scenario: Create a project
- **WHEN** a board member submits name "Dark Factory", key `DF`, repo `https://git.example.org/peter/dark-factory.git`, image, base `main` and a forge credential
- **THEN** the project is stored and appears in the project list

#### Scenario: Non-HTTPS repository
- **WHEN** the repository URL uses `ssh://` or `http://`
- **THEN** the form shows a validation error and nothing is stored

#### Scenario: Key in the edit form
- **WHEN** a board member opens the edit form of project `DF`, with or without tasks
- **THEN** the key is shown read-only

#### Scenario: Changing the key of a used project
- **WHEN** a board member edits the key of a project that has tasks
- **THEN** the change is rejected with a validation error

#### Scenario: Changing the key of an unused project
- **WHEN** an edit request for project `DF`, which has no tasks, carries a different key
- **THEN** the change is rejected with a validation error and nothing is stored

#### Scenario: Project image with its own adapter
- **WHEN** a board member sets the adapter command `/usr/local/bin/my-acp-adapter` on project `DF`
- **THEN** it is stored and the form shows it on the next edit

#### Scenario: Adapter command left empty
- **WHEN** a board member saves a project with an empty adapter command
- **THEN** the project uses the instance's harness image and adapter

## ADDED Requirements

### Requirement: Project image source
The project form SHALL offer the project image as one choice, "Project image" in the group "Sandbox": "Image" with a required image reference, "Build from repository" (only while image builds are enabled, see `image-builds`), or "Instance default" (only while a default image is configured), and keep showing a choice the project still uses. Projects that existed before this setting SHALL keep their image as "Image".

#### Scenario: Choices shown
- **WHEN** image builds are enabled, `sandbox.defaultImage` is `ghcr.io/example/base:1` and a board member opens the form of a project on "Image"
- **THEN** "Project image" shows the radio rows "Image" ("A ready-made image reference.") with the reference field below it, "Build from repository" ("Built from .dark-factory/Containerfile on the base branch.") and "Instance default" ("ghcr.io/example/base:1"), in this order

#### Scenario: New project on the default image
- **WHEN** a default image is configured and a board member creates a project with "Instance default"
- **THEN** the project is stored without an image reference

#### Scenario: Image choice without reference
- **WHEN** a board member saves "Image" with an empty reference
- **THEN** the form shows the error "Enter an image reference." under the reference field and nothing is stored

#### Scenario: No default configured
- **WHEN** no default image is configured
- **THEN** the form doesn't offer "Instance default"

### Requirement: Leaving the build source
Switching a project away from "Build from repository" SHALL cancel the project's running build and keep its build history.

#### Scenario: Switch to an image during a build
- **WHEN** build 4 of `DF` is running and a board member saves `DF` with "Image"
- **THEN** build 4 is `cancelled` and the build pages of builds 1 to 4 stay reachable

### Requirement: Default image
The control plane SHALL read the optional instance setting `sandbox.defaultImage`. Projects with the image source "Instance default" SHALL run it.

#### Scenario: Default image used
- **WHEN** `sandbox.defaultImage` is `ghcr.io/example/base:1` and project `DF` uses "Instance default"
- **THEN** runs of `DF` use `ghcr.io/example/base:1`

### Requirement: Project without usable image source
A project SHALL count as misconfigured when it uses "Instance default" and no default image is configured, or "Build from repository" and image builds are not enabled. At startup the control plane SHALL log one warning listing these projects; it SHALL still start. The project's settings page SHALL show the notice "No project image" naming the missing setting, and the chosen image source SHALL stay selected, described as not configured.

#### Scenario: Default image removed
- **WHEN** the operator removes `sandbox.defaultImage` while project `DF` uses "Instance default" and the control plane restarts
- **THEN** the startup log warns naming `DF`, and the settings page of `DF` shows the notice "No project image" with "DF uses the instance default image, but the instance configuration sets no sandbox.defaultImage. Its tasks stay queued. Choose another image source and save.", and "Instance default" stays selected, described as "Not configured: the instance sets no sandbox.defaultImage."
