# AI-Native Operating System --- Project Brief & Development Handoff

**Document purpose:** Transfer the current project discussions,
architectural direction, decisions, open questions, and proposed
development roadmap into Claude Code as persistent project context.

**Status:** Early concept and architecture exploration. This document
captures the current thinking; it is not a finished technical
specification. Treat proposed technologies and architecture as
hypotheses to validate, not immutable decisions.

------------------------------------------------------------------------

## 1. Project vision

We want to explore and build an **AI-native, context-and-intent-driven
operating system**.

Working description:

> An operating system where persistent data, context and capabilities
> form the foundation of computing, while applications, interfaces,
> workflows and hardware adapters can be dynamically generated or
> adapted according to user intent.

The ambition is not simply to add a chatbot or AI assistant to Linux.
The ambition is to investigate a different computing model in which:

-   Users express outcomes and intent rather than manually navigating a
    fixed sequence of applications.
-   Context can persist across tasks and applications, subject to
    explicit permissions.
-   Software capabilities can be discovered and composed into
    task-specific environments.
-   Dynamic applications and workflows can be generated when needed.
-   Hardware functionality can be discovered, adapted, validated and
    exposed through standard capabilities.
-   Traditional applications remain supported.
-   The system remains secure, auditable, predictable and useful without
    requiring every task to be performed by an AI agent.

The project should be developed with intellectual honesty. Do not assume
the idea is unprecedented or that existing operating systems cannot
implement it. The central research question is whether a coherent new
architecture can deliver meaningful advantages over adding features to
Windows, macOS or Linux.

## 2. Why investigate a different OS architecture?

Traditional general-purpose operating systems are organised around
abstractions such as:

-   Applications and application windows
-   Files and directories
-   Processes and services
-   Device drivers
-   Conventional user and application permissions
-   Application-specific data stores and integrations

These abstractions are useful and mature. They should not be dismissed.
However, AI changes how people may interact with computing: users
increasingly describe desired outcomes, and software agents can
coordinate multiple tools and services.

The project hypothesis is that an OS designed around **intent, context
and capabilities** may coordinate work more naturally than a system
where each application owns its own interface, workflow and data silos.

This is a hypothesis to test, not a proven claim that conventional OS
architecture is incapable of supporting these features.

### The differentiation test

Before investing heavily in a new OS, continually ask whether the
architecture provides something that:

1.  Is central to the proposed OS.
2.  Cannot be delivered effectively as an ordinary application or
    isolated OS service.
3.  Would require significant architectural changes to retrofit
    coherently into existing systems.
4.  Provides measurable advantages to users or developers.
5.  Is not trivially replicated by an incumbent without adopting similar
    underlying architecture.

If we cannot establish a defensible architectural advantage, a new
general-purpose OS may not be justified.

## 3. Foundational principles

These are the current working principles:

1.  **Intent over application navigation** --- users describe outcomes;
    the system plans how to achieve them.
2.  **Context over isolated app memory** --- useful context can persist
    across tasks and applications, with policy-enforced access.
3.  **Data outlives interfaces** --- a generated application or
    workspace can disappear without losing the underlying user data.
4.  **Capabilities over monolithic applications** --- reusable
    capabilities can be composed into task-specific workflows.
5.  **Permission before access** --- context and capabilities are
    protected resources; AI cannot grant itself permissions.
6.  **Stable foundations, dynamic experiences** --- security boundaries
    and core execution foundations must remain predictable even if
    interfaces and workflows are dynamic.
7.  **Hardware capability independence** --- device usefulness should
    not be unnecessarily dependent on a manufacturer's application or
    software ecosystem.
8.  **Compatibility** --- traditional third-party applications must
    continue to work.
9.  **Dynamic software and dynamic hardware adaptation** --- both should
    use a common capability model where appropriate.
10. **Verified capability, not magical unlocking** --- expose the
    functionality that can be safely and legitimately discovered and
    validated; do not assume undocumented or protected features can
    always be accessed.

## 4. Proposed high-level architecture

The architecture is provisional and should be refined through design
reviews and prototypes.

``` text
                  USER EXPERIENCE
       Intent interface / Voice / Traditional desktop
             Dynamic task-specific interfaces
                           |
                           v
                 AI ORCHESTRATION ENGINE
          Intent understanding / Planning / Agents
            Capability discovery and composition
                           |
           +---------------+----------------+
           |                                |
           v                                v
     CONTEXT ENGINE                 CAPABILITY RUNTIME
   Persistent user context         Registry / Discovery
   Projects / Preferences          Execution / Validation
   Work / Business data            Versioning / Provenance
           |                                |
           +---------------+----------------+
                           |
            +--------------+--------------+
            |                             |
            v                             v
  DYNAMIC SOFTWARE ENGINE       HARDWARE ADAPTATION ENGINE
  Temporary apps                Device discovery
  Interfaces and workflows      Protocol adapters
  Task environments             Hardware capabilities
            |                             |
            +--------------+--------------+
                           |
             SECURITY AND SYSTEM SERVICES
       Identity / Permissions / Isolation / Audit
                  Lifecycle / Policy
                           |
                           v
                    LINUX FOUNDATION
       Kernel / Drivers / Networking / Filesystems
```

Potential major subsystems:

-   Intent Interface
-   AI Orchestration Engine
-   Context Engine
-   Context Permission Manager (CPM)
-   Unified Capability Runtime (UCR)
-   Dynamic Software Engine
-   Hardware Adaptation Engine
-   Application Compatibility Layer
-   Security and System Services
-   Linux foundation

The AI model is not the trusted security authority. OS services enforce
permissions, isolation and execution policy.

## 5. Context Engine and Context Permission Manager

### 5.1 Context model

The OS should support shared context that can be useful across
applications and tasks. Potential context categories include:

-   Personal preferences
-   Projects
-   Work and business context
-   Financial context
-   Communications
-   Knowledge and documents
-   Identity and account context
-   Activity and task context

This does **not** mean all information should be placed in one giant
unrestricted database or object.

The working principle is:

> Unified logically, isolated by policy, distributed physically.

Context should retain source ownership, provenance, sensitivity, access
policy, retention requirements and deletion semantics.

### 5.2 Context permissions

A Context Permission Manager should govern access to context
independently of ordinary file and hardware permissions.

A permission decision should be able to express:

-   Which context category or resource?
-   Which requesting application, agent or capability?
-   For what purpose?
-   Read, create, modify, delete or share?
-   For how long?
-   One-time, session-based or persistent?
-   Is user approval required?
-   Can access be revoked?
-   How is access audited?

The AI agent may request access but must not grant access to itself.

### 5.3 Security risks to design against

Explicitly consider:

-   Prompt injection from websites, documents and other untrusted
    content
-   Memory poisoning
-   Data exfiltration
-   Confused-deputy problems
-   Privilege escalation
-   Cross-context leakage
-   Malicious or compromised generated applications
-   Unauthorised persistence and sharing
-   Inadequate revocation or auditability

Use least privilege, purpose limitation, provenance, explicit policy
enforcement, sandboxing, audit logs and revocation.

## 6. Unified Capability Runtime (UCR)

This is currently the proposed foundational subsystem and a strong
candidate for the first substantial prototype.

### 6.1 Core idea

Treat useful software functions and hardware functions as discoverable,
permission-controlled capabilities.

Examples:

**Software capabilities** - Generate PDF/document - Send email - Search
information - Create chart or dashboard - Schedule calendar event -
Store or retrieve business records - Process data - Generate reports

**Hardware capabilities** - Configure mouse DPI - Read mouse battery
status - Control supported device lighting - Capture camera image - Read
sensor values - Switch a relay - Read printer status - Control supported
audio settings

### 6.2 Capability description

Each capability should have a machine-readable manifest describing at
least:

-   Stable capability identifier
-   Human-readable name and description
-   Provider and implementation identity
-   Input schema
-   Output schema
-   Required permissions
-   Side effects
-   Risk classification
-   Supported platform/device/firmware versions where relevant
-   Validation status and test evidence
-   Version and compatibility information
-   Provenance and integrity information
-   Whether it requires user confirmation

The runtime should support:

-   Capability discovery
-   Registration and deregistration
-   Policy checks
-   Execution
-   Input/output validation
-   Sandboxing
-   Versioning
-   Provenance
-   Logging and audit
-   Health and lifecycle management
-   Revocation and rollback

### 6.3 Example composition

User intent:

> "Create an invoice for this customer, save it in my business records
> and email it."

Possible capability composition:

``` text
Customer context (permission check)
        |
Invoice generation
        |
PDF generation
        |
Business-record storage (permission check)
        |
Email sending (external side-effect confirmation)
```

Applications and agents should consume standard capability interfaces
rather than each reimplementing every function.

This should remain optional. A specialised application may use its own
implementation if it is better suited to the task.

## 7. Dynamic Software Engine

The OS should support traditional applications and dynamically generated
task environments.

### 7.1 Two kinds of software experience

**Traditional applications** - Continue to install and run. - Do not
have to migrate to our architecture. - May optionally expose
capabilities through OS APIs. - Should be supported through an
application compatibility layer.

**Dynamic applications/environments** - Generated or assembled in
response to a task. - Compose existing capabilities. - Have
task-specific interfaces and workflows. - May be temporary. - Can
optionally be saved as reusable workflows or environments. - Must not
own the only copy of important user data.

### 7.2 Lifecycle

A possible lifecycle:

``` text
User intent
   -> Plan
   -> Discover capabilities
   -> Check context and permissions
   -> Generate/assemble interface and workflow
   -> Execute in isolated environment
   -> Preserve user data and useful results
   -> Close, retain or save the environment
```

Dynamic generation needs validation, versioning, sandboxing, resource
limits, provenance, persistence policy and rollback.

Do not let generated code run with unrestricted host privileges.

## 8. Hardware Adaptation Engine

A major part of the vision is reducing unnecessary dependence on
manufacturer applications and bespoke integrations.

### 8.1 Goal

The OS should discover devices, identify their interfaces and supported
functions, and expose verified functionality through standard
capabilities.

Potential workflow:

``` text
Device connected
   -> Hardware discovery
   -> Identify vendor/product/interface/descriptors
   -> Gather documentation and protocol evidence
   -> Determine accessible functions
   -> Select or generate user-space adapter
   -> Validate in isolation
   -> Register verified capabilities
   -> Expose capabilities to applications and agents
```

### 8.2 Important technical distinctions

Do not treat all hardware adaptation as the same problem:

1.  **Standard protocols** --- e.g. USB HID or serial. Existing kernel
    support or user-space APIs may already be sufficient.
2.  **User-space adapters** --- e.g. configuration utilities for a mouse
    or RGB device. This is a promising early target.
3.  **Proprietary protocols** --- may be undocumented, encrypted,
    authenticated or firmware-dependent. AI cannot magically bypass
    these constraints.
4.  **Kernel drivers** --- high-risk and require rigorous review,
    testing and signing/verification policies.
5.  **Firmware updates/modifications** --- separate and especially
    sensitive; do not perform automatically.

The initial focus should be user-space adapters. AI must not generate
and immediately load arbitrary kernel drivers.

### 8.3 Adapter quality and reuse

Generated adapters should be:

-   Sandboxed
-   Tested against real device/firmware versions
-   Versioned and reproducible
-   Auditable
-   Permission-scoped
-   Reusable through a Hardware Capability Repository
-   Revocable and updateable

A successful adapter should not need to be regenerated for every user.

Where possible, support manufacturer-published machine-readable
capability descriptions as well as AI-assisted discovery.

## 9. Existing Razer mouse project as an example

A practical inspiration came from a native macOS application built for a
**Razer Viper Ultimate**, because the newer Razer Synapse for Mac did
not list the device as supported.

The application: - Controls DPI stages - Controls polling rate -
Controls sleep timer - Reads battery information - Controls lighting -
Provides a menu-bar switcher - Saves settings to the mouse itself

It sends Razer's own 90-byte commands as plain USB requests. The user
reported that macOS therefore does not ask for Input Monitoring
permission.

Do not claim the protocol was reverse-engineered from scratch. The exact
source of protocol knowledge has not been established.

This example illustrates the opportunity: hardware may retain useful
functionality even when the manufacturer's current application does not
support it. An OS-level adapter could expose verified functions as
standard capabilities.

## 10. Raspberry Pi as the hardware adaptation laboratory

The agreed product strategy is:

-   **Primary product target:** General-purpose PCs.
-   **Experimental hardware platform:** Raspberry Pi-class devices,
    especially Raspberry Pi 5.
-   **Initial development computer:** User's MacBook Air M2, 15-inch,
    2023, 8 GB unified memory.

Raspberry Pi should not be the only target. It is a useful hardware lab
for device discovery, adapters, sensors, GPIO and embedded/edge
experiments.

Potential tests: - USB mouse and keyboard discovery - USB camera
discovery and supported controls - USB storage - USB-to-serial devices -
Arduino communication - GPIO sensors - Relay modules and actuators -
Device capability registration and permission checks

USB and GPIO are different adaptation domains and should have
appropriate adapter interfaces.

For relays and actuators, build safety controls and explicit
confirmation for potentially hazardous actions. Do not treat a GPIO pin
as a harmless software-only capability.

## 11. Platform and development strategy

### 11.1 Use Linux as the foundation

The decision so far is to build on Linux rather than immediately create
a new kernel.

The innovation is expected to live primarily in the system architecture
and services above the kernel.

Reuse mature components where sensible:

  Requirement                      Candidate Linux technology
  -------------------------------- -----------------------------------------
  Kernel and hardware support      Linux kernel
  Service management               systemd
  IPC                              D-Bus or a carefully designed local RPC
  Process isolation                Namespaces and cgroups
  Syscall restriction              seccomp
  Device discovery                 udev, sysfs, USB APIs
  Desktop display                  Wayland
  Application isolation            Bubblewrap, Flatpak or OCI containers
  Networking                       NetworkManager
  Arch-based ISO                   Archiso
  Alternative live image tooling   Debian Live

These are candidates, not final decisions. Evaluate trade-offs before
committing.

### 11.2 Distribution strategy

A possible route is: - Start with an ARM64 Linux development VM. - Build
our system services independently of the desktop. - Integrate the
services into a Linux image. - Add a custom desktop experience later. -
Produce an experimental bootable ISO. - Expand hardware and architecture
support after the core design is proven.

Omarchy is a useful example of building a distinctive Linux experience
by reusing Linux and existing components, rather than writing every
low-level component. However, Omarchy is not the same architecture as
this proposed AI-native OS.

### 11.3 Mac development machine

The user has: - MacBook Air 15-inch (2023) - Apple M2 - 8 GB unified
memory

The Mac can be the main development computer.

Suggested approach: - macOS for editing, Git and development tools. -
UTM/QEMU for an ARM64 Linux virtual machine. - Ubuntu Server ARM64
initially for service development, or another ARM64 Linux environment
after evaluating the target distribution. - VS Code or another editor. -
Rust and Python are candidate implementation languages. - External AI
APIs initially; avoid requiring large local models on an 8 GB machine.

Suggested initial VM allocation: - 2--3 virtual CPUs - Approximately 3
GB RAM - 35--40 GB virtual disk

These are starting values, not fixed requirements. Keep the host
responsive and adjust based on actual memory use.

Do not run a large local model, Docker Desktop, a VM and multiple heavy
applications simultaneously on this 8 GB machine.

### 11.4 Architecture targets

The Mac is ARM64. We can develop and test ARM64 Linux first.

The intended product is a general-purpose PC OS, so x86-64 support will
also be important. Cross-architecture builds and emulation can be slower
and may have limitations.

For Archiso, build in an appropriate native architecture environment; do
not assume unsupported cross-architecture build paths work. Evaluate the
selected image tooling and target architecture before promising an ISO.

Physical testing on x86-64 PCs and a wider range of devices will
eventually be necessary. It is not required to begin architecture
development or produce the first experimental ARM64 ISO.

## 12. Product target strategy

The agreed direction:

> Build a general-purpose OS architecture that can also run on Raspberry
> Pi-class devices. Do not build a Raspberry Pi-only OS with the hope of
> later turning it into a PC OS.

Potential deployment profiles from the same architecture:

-   Desktop
-   Workstation
-   Edge/embedded
-   Headless/server

The core Context Engine, Permission Manager, Capability Runtime and AI
Orchestrator should be as hardware-independent as possible.
Hardware-specific implementations belong behind stable system
interfaces.

The first public target should be a defined subset of PCs, not a promise
to support every computer and peripheral immediately.

## 13. Proposed implementation roadmap

This roadmap is provisional. Refine it as architecture and feasibility
are validated.

### Stage 0 --- Research and architecture specification

-   Define core terminology and abstractions.
-   Write architecture decision records (ADRs).
-   Define trust boundaries and threat model.
-   Define capability manifest format.
-   Define context data model and permission semantics.
-   Decide IPC/API conventions.
-   Compare Rust/Python implementation boundaries.
-   Choose initial Linux base and image tooling.

**Exit condition:** A reviewed architecture document and a small set of
implementable interfaces.

### Stage 1 --- System foundation

-   Create repository and development workflow.
-   Set up ARM64 Linux VM.
-   Create a minimal system service.
-   Establish service-to-service communication.
-   Add logging, configuration and versioning.
-   Add basic test harnesses.

**Exit condition:** Our services can run reliably on Linux independently
of a custom desktop.

### Stage 2 --- Unified Capability Runtime prototype

-   Design capability manifest.
-   Implement registry.
-   Implement discovery and registration.
-   Implement input/output schema validation.
-   Implement execution API.
-   Implement permission checks.
-   Add audit logging.
-   Add one or two harmless capabilities, such as a local document
    conversion or file metadata query.

**Exit condition:** A client can discover a capability, request
execution, pass policy checks and receive a validated result.

### Stage 3 --- Context Engine and Permission Manager

-   Define context resources and provenance.
-   Implement a minimal storage layer.
-   Define context categories and sensitivity.
-   Implement purpose-bound access requests.
-   Add read/write/create/share permissions.
-   Add time-scoped grants and revocation.
-   Add audit trail.
-   Test isolation between two simulated applications/agents.

**Exit condition:** Two independent clients can share permitted context
while access restrictions are enforced by the system, not the AI model.

### Stage 4 --- AI orchestration

-   Define structured intent input.
-   Build planning and capability-discovery interfaces.
-   Make the agent request capabilities through UCR.
-   Require policy checks for every operation.
-   Require user confirmation for consequential or external side
    effects.
-   Treat external content as untrusted data.
-   Test prompt-injection and confused-deputy scenarios.

**Exit condition:** An AI agent can compose multiple capabilities
without bypassing system policy.

### Stage 5 --- Dynamic software environments

-   Build a minimal task-specific UI generator.
-   Compose existing capabilities into workflows.
-   Run generated code in isolation.
-   Define temporary environment lifecycle.
-   Preserve task data independently of the generated interface.
-   Support saving and reusing validated workflows.
-   Add rollback and resource limits.

**Exit condition:** Demonstrate a task environment created for one
intent, safely executed, and closed without losing its underlying data.

### Stage 6 --- Hardware adaptation prototype

-   Start on Raspberry Pi 5.
-   Implement device discovery.
-   Begin with standard USB devices and user-space APIs.
-   Create a hardware adapter manifest.
-   Implement isolated adapter execution.
-   Test against a small set of physical devices.
-   Register verified device capabilities in UCR.
-   Add GPIO adapters as a separate subsystem.
-   Add adapter versioning and compatibility tests.

**Exit condition:** At least one physical device exposes a verified
function through the same capability interface used by software
services.

### Stage 7 --- Desktop and compatibility

-   Evaluate existing Wayland compositors and desktop components.
-   Design our own intent-oriented shell and launcher.
-   Integrate dynamic task environments.
-   Preserve access to conventional applications.
-   Define app packaging and compatibility strategy.
-   Ensure conventional applications do not automatically receive broad
    context access.

**Exit condition:** A user can use the system as a desktop while
conventional apps and our new capability model coexist.

### Stage 8 --- Experimental ISO 0.1

Proposed first ISO acceptance criteria: - Boots in a VM. - Starts system
services. - Provides a basic desktop or usable shell. - Includes the
capability registry and runtime. - Includes basic context and permission
management. - Provides a basic intent interface. - Runs at least one
dynamically composed task environment. - Discovers at least one
supported hardware class. - Has logs, diagnostics and recovery path.

An experimental ISO is not a production-ready OS. Before public
production use, require security review, installer testing,
upgrade/rollback testing, hardware compatibility testing and clear
release notes.

## 14. Security and reliability requirements

Security must be foundational, not a later feature.

Minimum design requirements: - Least privilege. - Explicit trust
boundaries. - No AI self-authorization. - Sandboxed generated
applications and adapters. - Strict capability input/output
validation. - Context provenance. - Purpose-bound permissions. - User
confirmation for sensitive actions. - Auditable access and side
effects. - Revocation and rollback. - Secure update and package
provenance. - Resource limits and denial-of-service protection. - Safe
handling of untrusted documents, webpages and tool outputs. -
Fail-closed behaviour for high-risk operations.

The OS should distinguish: - Read-only actions - Local writes - External
communication - Financial or consequential actions - Hardware
actuation - Kernel-level operations - Firmware changes

These categories should have different policy and confirmation
requirements.

## 15. Risks and assumptions to keep challenging

Do not overstate the project's novelty or feasibility.

1.  Existing OS vendors can implement many of these features. Our
    advantage must be demonstrated.
2.  A new kernel is not necessarily needed; the architectural innovation
    may be above the kernel.
3.  A unified context model can create serious privacy and security
    risks if not isolated.
4.  AI-generated applications can be unsafe or unreliable without
    validation and sandboxing.
5.  AI cannot automatically understand or bypass every proprietary
    hardware protocol.
6.  Kernel drivers and firmware operations are much riskier than
    user-space adapters.
7.  Hardware support is a major compatibility challenge.
8.  Local AI inference may be constrained by device resources;
    hybrid/local/cloud options should be evaluated.
9.  Offline behaviour, latency, power use, deterministic execution and
    API costs matter.
10. Dynamic software must not make the system unpredictable or difficult
    to debug.
11. Compatibility with conventional applications is important for
    adoption.
12. A bootable ISO is only an early milestone, not proof of a mature OS.

## 16. First proof-of-concept recommendation

Start with the **Unified Capability Runtime**, not the desktop and not
the kernel.

Build a minimal Linux service with:

-   A capability manifest format.
-   A local registry.
-   A discovery API.
-   An execution API.
-   Input/output validation.
-   A basic policy check.
-   Audit logs.
-   Two simple capabilities.

For example: 1. Read permitted file metadata. 2. Generate a simple
document or report.

Then build a tiny client that discovers and invokes those capabilities.

After that, add a second client with different permissions to prove that
the runtime enforces access consistently.

This will test the most important architectural claim: software
functions can be exposed and composed as standard, policy-controlled
capabilities independently of the application interface.

## 17. Working principles for Claude Code

When assisting with this project:

-   Treat this document as the current project brief, not a final
    specification.
-   Help challenge assumptions rather than simply agreeing.
-   Distinguish facts, design proposals, hypotheses and unverified
    claims.
-   Prefer small runnable prototypes over speculative large
    implementations.
-   Do not start building a custom kernel unless a demonstrated
    requirement justifies it.
-   Do not begin with a custom desktop or ISO before the core services
    have a working prototype.
-   Keep conventional application compatibility in scope.
-   Make security and permission enforcement system-controlled.
-   Design stable interfaces between the Context Engine, UCR, AI
    Orchestrator, Dynamic Software Engine and Hardware Adaptation
    Engine.
-   Use architecture decision records for important choices.
-   Maintain tests and threat models as the design evolves.
-   Avoid unnecessary dependencies and keep the development environment
    usable on an M2 Mac with 8 GB RAM.
-   Do not assume every device feature can be unlocked.
-   Do not execute generated adapters with unrestricted privileges.
-   Keep the first release scope realistic.

### Suggested initial repository structure

This is a starting proposal, not a requirement:

``` text
our-os/
├── README.md
├── docs/
│   ├── vision.md
│   ├── architecture.md
│   ├── threat-model.md
│   ├── capability-model.md
│   └── decisions/
├── system/
│   ├── capability-runtime/
│   ├── context-engine/
│   ├── context-permission-manager/
│   ├── ai-orchestrator/
│   ├── dynamic-software-engine/
│   └── hardware-adaptation/
├── interfaces/
│   ├── capability-manifests/
│   ├── context-api/
│   └── system-api/
├── adapters/
│   ├── software/
│   └── hardware/
├── desktop/
├── packaging/
├── tests/
│   ├── integration/
│   ├── security/
│   └── hardware/
└── tools/
```

## 18. Immediate next steps

The next conversation or coding session should not attempt to implement
the whole OS.

Recommended order:

1.  Review this brief and identify contradictions, missing decisions and
    technically risky assumptions.
2.  Produce a concise architecture proposal and threat model.
3.  Define the first version of the capability manifest.
4.  Choose the first implementation language and IPC approach based on a
    small prototype.
5.  Set up the ARM64 Linux VM on the M2 Mac.
6.  Implement the smallest working Capability Runtime.
7.  Test it with two capabilities and two clients with different
    permissions.

**The immediate goal is not "build an OS." It is "prove the core system
architecture can work."**

------------------------------------------------------------------------

## 19. Project summary in one paragraph

We are exploring a Linux-based, AI-native general-purpose operating
system built around intent, persistent permission-controlled context and
a unified capability runtime. Traditional applications remain supported,
while dynamic task-specific applications and workflows can be generated
and composed from reusable software and hardware capabilities. An AI
orchestration engine helps understand user intent and coordinate
execution, but trusted OS services enforce permissions, isolation and
validation. A hardware adaptation engine discovers devices and exposes
verified functions through reusable user-space adapters and standard
capability interfaces. Development will begin on an Apple M2 MacBook Air
(8 GB RAM) using an ARM64 Linux VM, with Raspberry Pi 5 serving as a
hardware adaptation test platform. The primary product target is
general-purpose PCs, with ARM64 and x86-64 support considered over time.
The first major engineering milestone is a working Unified Capability
Runtime, not a custom kernel or desktop.
