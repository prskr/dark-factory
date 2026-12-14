# Spec Delta

## MODIFIED Requirements

### Requirement: Configuration forms as modals
Creating a project, a model provider or a persona, and creating and editing a credential reference or a routine, SHALL happen in a modal over its list (a full-height sheet below 768 px). A validation error SHALL keep the modal open with the entered values and the error at the field. Saving SHALL close the modal; a saved credential reference or routine SHALL update the list without a page load, and a new project, model provider or persona SHALL open its settings page.

#### Scenario: Validation error in the modal
- **WHEN** a credential reference is submitted without a key
- **THEN** the modal stays open with "Key is required." at the Key field and the other values kept

#### Scenario: Saved project
- **WHEN** a board member creates project `WEB` in the "New project" modal
- **THEN** the modal closes and the settings page of `WEB` opens

#### Scenario: Saved model provider
- **WHEN** a board member creates provider "Anthropic work" in the "New model provider" modal
- **THEN** the modal closes and the settings page of "Anthropic work" opens

#### Scenario: Invalid routine schedule
- **WHEN** a routine is submitted with schedule `every night`
- **THEN** the modal stays open with "Not a cron expression. Use five fields: minute, hour, day of month, month, day of week." at the Schedule field and the other values kept

### Requirement: Configuration pages on phones
Project, persona, credential and routine pages SHALL be reachable on any screen. Below 768 px, the navigation SHALL include Projects and Routines but not Personas or Credentials.

#### Scenario: Phone navigation
- **WHEN** the UI is opened at 390 px width
- **THEN** the navigation shows Tasks, Routines and Projects but not Personas or Credentials

#### Scenario: Routines on a phone
- **WHEN** `/routines` is opened at 390 px width
- **THEN** the routine list is shown without horizontal page scrolling
