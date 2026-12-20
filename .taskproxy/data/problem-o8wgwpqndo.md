---
id: "o8wgwpqndo"
type: "problem"
name: "A browser can't connect to a computer, even on the same Wi-Fi"
tags: []
order: "rX0W8"
created: "2026-12-19T17:00:00Z"
updated: "2026-12-19T17:00:00Z"
---

## Summary

Connecting from www.taskproxy.com to a computer fails with "This browser and the computer couldn't reach each other", even with the phone and the computer on the same Wi-Fi, and across different networks too. The computer's firewall drops what the phone sends first, the phone's browser hides its own address on the network, and there is nothing to relay the connection when a direct one fails.

## Who

Anyone opening one of their computers from a phone or another browser, and anyone connecting two computers on different networks.

## How

1. Turn on Remote Connections on a Linux computer whose firewall (firewalld or ufw) is on, as it is by default.
2. On a phone on the same Wi-Fi, open www.taskproxy.com, sign in, and Connect to that computer.
3. After about 30 seconds it says the two couldn't reach each other.
