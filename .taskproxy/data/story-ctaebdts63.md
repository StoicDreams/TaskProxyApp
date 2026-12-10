---
id: "ctaebdts63"
type: "story"
name: "Ollama installed on macOS is damaged"
tags:
  - "problem:ollama-installed-on-macos-is-damaged"
order: "zzzZa"
created: "2026-12-10T04:45:38Z"
updated: "2026-12-10T04:45:38Z"
problem: "olmacdmg01"
solutions: ["olmacdmg02"]
tasks: ["olmacdmg03"]
---

## Problem

### Summary

Installing Ollama from Local Models on a Mac left an Ollama.app that macOS says is damaged and won't open.

## Implemented

### Copy Ollama's app with ditto

#### Summary

The install step copied the app with PowerShell's Copy-Item, which loses the bundle's links and attributes and so breaks its signature. Copy it with Apple's ditto, over no app left from before.

#### Tasks

- **Install Ollama's app on macOS with ditto** (Done): (2026-12-09, Claude.) `ollama::install_steps("macos")` quits a running Ollama, removes the old app, copies the new one with `ditto`, and always detaches the image. Test `macos_copies_ollamas_app_with_ditto_over_none_left_from_before`.
