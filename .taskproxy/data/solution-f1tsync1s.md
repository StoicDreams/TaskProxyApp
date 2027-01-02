---
id: "f1tsync1s"
type: "solution"
name: "Sync a project with Task Story through a plugin, with tasks private"
tags:
  - "status:in-review"
  - "problem:work-planned-in-task-story-has-to-be-copied-into-task-proxy-by-hand"
order: "zzXu"
created: "2027-01-01T20:00:00Z"
updated: "2027-01-01T20:00:00Z"
---

## Summary

A Task Story plugin keeps a project's problems, solutions and tasks the same as in a Task Story space, by itself, after a preview the user confirms. A project's tasks are kept encrypted on the user's computer, no longer as files in the project.

## Testing

1. Apply the Task Story sync setup to the database, and deploy the API and the Task Story site.
2. In Task Proxy, open a small project whose tasks are files. Click **Make Tasks Private** on the Tasks page: the tasks are still listed, and their files are gone from `.taskproxy/data/`.
3. Install the Task Story plugin, turn it on for the project, open **Task Story** and connect it to your own space. The preview says what each side would get; click **Start Syncing**.
4. Change an item's summary in Task Proxy and another's in Task Story: each shows on the other side within two minutes, or at once with **Sync Now**.
5. Change the same item's summary on both sides: an alert and the Task Story page ask which to keep, and the one chosen shows in both.
6. Delete a task in Task Proxy: it's gone from Task Story.
