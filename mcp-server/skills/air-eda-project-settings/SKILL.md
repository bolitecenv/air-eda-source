---
name: air-eda-project-settings
description: Rename an AIR-eda project or edit product number, revision, stage, author, organization, description and tags without changing its ID.
---
# Project settings

Use list_projects to identify the editable project. Read get_project_info and retain its version string. The ID, linked directory, and saved versions stay independent from the display name.

Send only the requested fields to update_project_info with expected_version and preview=true. Inspect legend_changes. If printed text changes, show the old and new strings to the designer and confirm the intended change before setting accept_legend_changes. Use the same version for preview and commit. Set preview=false to save. On conflict reread the current settings, then review the change again. Verify with get_project_info.

A PCB text template may include `${PROJECT_NAME}`, `${PRODUCT_NUMBER}`, `${REVISION}`, `${STAGE}`, `${AUTHOR}` and `${ORGANIZATION}`. Recheck DRC and the affected legends after expansion. Keep fabrication data and sharing permissions separate. Never infer approval to order, publish or send a design from its stage.
