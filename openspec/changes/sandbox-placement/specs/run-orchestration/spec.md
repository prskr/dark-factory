## ADDED Requirements

### Requirement: Runs wait for a configured sandbox profile
A due task SHALL NOT start a run while the sandbox profile its run would get (persona, then project, `sandbox-profiles`) is not configured. The task SHALL keep its status and take no run slot, and a `queued` task SHALL show why. Once the profile resolves to a configured one or to none, the task SHALL be due again under the other start conditions (project image, free slot, resume time). Started runs SHALL NOT be affected.

#### Scenario: Waiting for a removed profile
- **WHEN** task `DF-4` of persona `linus` is queued, `linus` selects no profile and project `DF` selects `large`, which is not configured
- **THEN** no run starts and the "Now" section of the task's details shows, below "queued", "Waits for sandbox profile large: the instance does not configure it." with "large" linking to the settings page of project `DF`

#### Scenario: Persona's profile named
- **WHEN** task `DF-5` of persona `reviewer` is queued and `reviewer` selects `light`, which is not configured
- **THEN** no run starts and the second line reads "Waits for sandbox profile light: the instance does not configure it." with "light" linking to the settings page of persona `reviewer`

#### Scenario: Selection changed
- **WHEN** task `DF-4` waits for profile `large`, nothing else blocks it, and a board member sets project `DF` to "Instance default"
- **THEN** a run of `DF-4` starts within one scheduler tick

#### Scenario: Image still missing
- **WHEN** task `DF-4` waits for profile `large` and for a successful image build of `DF`, and a board member sets project `DF` to "Instance default"
- **THEN** no run starts, and the second line shows the image wait

#### Scenario: Both missing
- **WHEN** task `DF-4` is queued, `DF` has no usable image and selects the unconfigured profile `large`
- **THEN** the second line shows the image wait, and after the image becomes usable it shows the profile wait and no run starts

#### Scenario: Rate-limited task
- **WHEN** task `DF-6` is `rate_limited` until 14:00 and its resolved profile `large` is not configured
- **THEN** after 14:00 no run starts and `DF-6` stays `rate_limited`

#### Scenario: Other tasks keep starting
- **WHEN** task `DF-4` waits for profile `large` and task `WEB-2` of a project without a profile is due
- **THEN** a run of `WEB-2` starts within the concurrent run limit, and `DF-4` takes no slot

### Requirement: Unknown sandbox profile at provisioning
When a run reaches provisioning with a sandbox profile that the provisioning replica's configuration does not define, the control plane SHALL NOT create a pod and SHALL end the run with outcome `provisioning_failed` and a detail naming the profile.

#### Scenario: Replicas with different configurations
- **WHEN** during a rollout run 3 of `DF-7` was created by a replica that configures profile `large` and is provisioned by a replica that does not
- **THEN** no pod is created, run 3 ends `provisioning_failed` with a detail that contains "sandbox profile large is not configured", and the task is resumed or failed per "Automatic resume after infrastructure failures"
