---
id: "ozuhfenenb"
type: "solution"
name: "Relay a connection through api.myfi.ws when a direct one fails"
tags:
  - "status:in-review"
  - "problem:a-browser-can-t-connect-to-a-computer-even-on-the-same-wi-fi"
order: "rX0W8"
created: "2026-12-19T17:00:00Z"
updated: "2026-12-19T18:00:00Z"
---

## Summary

api.myfi.ws's STUN server (api_stun) is now also a relay (TURN). `GET remote/servers` lists it with a sign-in for the account that lasts a day, and api_service signs its password with a secret only the server has. The browser and Task Proxy (answering a browser, and connecting to another computer) each take an address on it, so when no direct path works the connection goes through the relay, still encrypted end to end. A connection made through it shows as **Relayed** with its browser or computer.

Nothing works until the server has it: follow the Ionos Backup repo's Remote Connections page, **Turn On the Relay** (firewall ports, the IONOS policy, the secret), deploy the Databases repo's `api_get_remote_servers`, release the Api and the website, then release Task Proxy.

## Testing

1. On a computer whose firewall is on (firewalld or ufw on Linux), turn on Remote Connections in Task Proxy.
2. On a phone on the same Wi-Fi, connect from www.taskproxy.com: it connects, and the computer's Remote Connections lists the browser as Relayed.
3. On the phone, switch to mobile data and connect again: it connects.
4. Connect two computers on different networks: they connect, shown as Relayed when no direct path works.
5. On the same network with the firewall allowing it, a connection still shows as Direct (same network).
