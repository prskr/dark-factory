# Spec Delta

## MODIFIED Requirements

### Requirement: Controls follow the design system
Text buttons SHALL be 40 px high from 1024 px (at least 44 px below) with a 10 px radius; Secondary buttons SHALL use the `border` border. Round accent actions (Send, Create task) SHALL be 44 px circles. Icon-only buttons SHALL have the one size and radius of the design's `Icon button` from 1024 px and be at least 44×44 px below. Checked radios and checkboxes SHALL use the strong accent color (`accent-strong`), which reaches at least 3:1 against the panel in both themes.

#### Scenario: Button on a desktop
- **WHEN** the Requests inbox is opened at 1440 px width
- **THEN** the Approve and Deny buttons of a pending approval are 40 px high with a 10 px radius

#### Scenario: Button on a phone
- **WHEN** the Requests inbox is opened at 390 px width
- **THEN** the Approve and Deny buttons are at least 44 px high

#### Scenario: Icon-only buttons share one size
- **WHEN** a task view with a queued message and the egress rules page are opened at 1440 px width
- **THEN** "Remove queued message", "Remove linked issue" and "Delete egress rule" have the same size and radius

#### Scenario: Scope radio
- **WHEN** a pending approval with scopes is rendered
- **THEN** the preselected scope radio is drawn in the strong accent color, not the browser's default blue

### Requirement: Failed actions show an error toast
When an action or a partial load of the UI fails with an error answer, the UI SHALL show the error's title and message as a toast in the toast region. It SHALL leave the region the action targets unchanged and SHALL NOT change the URL. Answers to invalid forms (422) and to conflicts (409) SHALL keep showing their message in place. When the action comes from an open modal dialog, the toast SHALL show above the dialog and be announced, and the dialog SHALL stay open.

#### Scenario: Action on an unknown task
- **WHEN** the UI asks to remove a queued message of `DF-404`, a task that does not exist
- **THEN** a toast "404 Not found" says "The task does not exist.", and the queued stack shows what it showed before

#### Scenario: Server error during an action
- **WHEN** an action fails because the database is unreachable
- **THEN** a toast "500 Error" with "Something went wrong. Try again." appears and the targeted region is unchanged

#### Scenario: Selecting a task fails
- **WHEN** loading the detail of a task selected in the list fails with a server error
- **THEN** a "500 Error" toast appears, the open task stays shown and marked in the list, and the URL stays the same

#### Scenario: Invalid form unchanged
- **WHEN** the composer is submitted with an empty description
- **THEN** the composer shows its error in place and no toast appears

#### Scenario: Action in an open dialog fails
- **WHEN** the confirm button of an open modal dialog fails with "404 Not found"
- **THEN** the toast is visible above the dialog, is announced by screen readers and has a "Dismiss" button, and the dialog stays open

## ADDED Requirements

### Requirement: Pages use only design tokens
Every page of the web UI SHALL take its colours, font sizes and corner radii from the design tokens of the stylesheet, which carry the names of the PenPot tokens. No page SHALL use a fixed palette colour or an arbitrary font size, line height, letter spacing or radius, in markup or in the stylesheet's own rules. A build that contains one SHALL fail its tests. The black scrim behind modal dialogs and sheets is the one exception and stays the same in both themes.

#### Scenario: Arbitrary font size in a page
- **WHEN** a page module renders an element with the class `text-[13px]`
- **THEN** the web UI's tests fail and name the class

#### Scenario: Arbitrary radius in a stylesheet rule
- **WHEN** a rule of the stylesheet applies `rounded-[12px]`
- **THEN** the web UI's tests fail and name the class

#### Scenario: Palette colour in a page
- **WHEN** any page renders an element with the class `bg-slate-900`
- **THEN** the web UI's tests fail and name the class

#### Scenario: Both themes from one token
- **WHEN** a page is shown with the system set to dark
- **THEN** every text, border and fill except the dialog scrim takes the dark value of the same token as in the light theme, with no page-specific colour
