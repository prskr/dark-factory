## ADDED Requirements

### Requirement: Context usage bar in the run card
A run card SHALL show, below the token table (after the "requests without usage" line, before the memory part), a line with the label "Context" and the text "used / size, percent" above a bar when the run has a stored context usage: `used` and `size` in the compact k and M format (exact values as tooltip) and the percent of `used` in `size`, rounded and capped at 100. A run without a stored value SHALL show no bar.

#### Scenario: Value shown
- **WHEN** the run has 142000 used of 200000
- **THEN** the run card shows "142k / 200k, 71%" with a bar filled to 71%, and the tooltip shows `142000 / 200000`

#### Scenario: No value
- **WHEN** the harness of the run never reported a context usage
- **THEN** the run card shows no context bar

#### Scenario: Window exceeded
- **WHEN** the run has 210000 used of 200000
- **THEN** the bar is full and the text shows "210k / 200k, 100%"

#### Scenario: Ended run
- **WHEN** a run ended with 90% context usage
- **THEN** its card still shows the bar at 90%

### Requirement: Context bar accessibility and refresh
The context bar SHALL expose its values as a meter for assistive technology and SHALL update without a reload when the stored value changes.

#### Scenario: Meter for assistive technology
- **WHEN** the run has 142000 used of 200000
- **THEN** the bar has role `meter` with minimum 0, maximum 200000 and current value 142000

#### Scenario: Live update
- **WHEN** the harness of a running run reports a new value while the page is open
- **THEN** the bar shows it without a reload

### Requirement: Bar colour
The context bar SHALL be in the neutral colour below 50%, in the warning colour from 50% and in the danger colour from 95%. From 50% the "used / size, percent" text SHALL take the colour of the bar; below 50% it stays in the muted text colour.

#### Scenario: Below 50%
- **WHEN** the run is at 49%
- **THEN** the bar is neutral and the text is muted

#### Scenario: From 50%
- **WHEN** the run is at 50%
- **THEN** the bar and the text are in the warning colour

#### Scenario: From 95%
- **WHEN** the run is at 95%
- **THEN** the bar and the text are in the danger colour
