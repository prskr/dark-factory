## ADDED Requirements

### Requirement: Context usage bar in the run card
A run card SHALL show, below the token table, a "Context" bar with the text "used / size, percent" when the run has a stored context usage: `used` and `size` in the compact k and M format (exact values as tooltip) and the percent of `used` in `size`, rounded and capped at 100. The bar SHALL expose its values as a meter for assistive technology. A run without a stored value SHALL show no bar. The bar SHALL update on a run change without a reload. No compaction event or marker SHALL be shown.

#### Scenario: Value shown
- **WHEN** the run has 142000 used of 200000
- **THEN** the run card shows "142k / 200k, 71%" with a bar filled to 71%, and the tooltip shows `142000 / 200000`

#### Scenario: No value
- **WHEN** the harness of the run never reported a context usage
- **THEN** the run card shows no context bar

#### Scenario: Window exceeded
- **WHEN** the run has 210000 used of 200000
- **THEN** the bar is full and the text shows "210k / 200k, 100%"

#### Scenario: Live update
- **WHEN** the harness of a running run reports a new value while the page is open
- **THEN** the bar shows it without a reload

#### Scenario: Ended run
- **WHEN** a run ended with 90% context usage
- **THEN** its card still shows the bar at 90%
