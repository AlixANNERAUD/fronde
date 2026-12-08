# 0010. Portability

Status: Accepted (2026-12-08)

## Context

The node runs on laptops and servers with different operating systems, and some confinement
APIs exist only on Linux.

## Decision

The node builds for Linux, macOS and Windows. Linux-only APIs (Landlock, seccomp, systemd
scopes) sit behind `cfg(target_os = "linux")`, and Unix-only ones behind `cfg(unix)`. Other
systems run without that confinement.

## Consequences

Good: one codebase runs everywhere, and the confinement code stays out of the other builds. Bad:
confinement is a Linux bonus, so macOS and Windows run agents without it.
