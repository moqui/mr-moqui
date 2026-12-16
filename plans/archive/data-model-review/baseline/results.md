# Recorded baseline results

What the [baseline](README.md) runs recorded on the capture machine, December 2026, at the pinned
[revisions](revisions.txt). A repeat compares with these.

## Physical catalogs

| Docker image | Configuration | Framework tables | Application set tables |
|---|---|---:|---:|
| postgres:18 | postgres | 653 | 1,519 |
| mysql:8 | mysql8 | 652 | 1,518 |
| mariadb:11.4 | mysql | 652 | 1,518 |

The counts above are transactional model tables. The image digests from Docker are

```text
postgres@sha256:edb0c08dc33befd0262ab3b5cf1c4f3f8cfd8b09e88c05b45adee29d6761ddb6
mysql@sha256:76f0358884cb92d9a086d24e5671c38048d3fef40f2588703d73eb55392d6b69
mariadb@sha256:250e1609e93c0e6aecf64bfbab2d84d5e89d2481540fe77447ff6c855c3b1873
```

### Differences already present

- PostgreSQL loaded 4,637 framework records and 21,203 with applications. The application catalog lacks the
  declared `SMITHY_GROUP_PARTY(siteId, partyId)` index. The table itself has the same name.
- **MySQL and MariaDB loads are partial.** Both reject `LocalizedEntityField` with error 1071. Three 255-character
  columns and a 63-character locale at four bytes per character exceed InnoDB's 3,072-byte key limit.
  Error 1406 affects `ARTIFACT_NAME` and `PK_TEXT` during framework loads and also `EFFECTS_NOTE` and
  `IDEMPOTENCY_NOTE` with applications. Other files then fail foreign key checks. Both report 3,038 loaded
  records for the framework and 10,606 with applications.
- In both application MySQL catalogs, `UserInvitationParty` covers `ORGANIZATION_PARTY_ID`. The relationship for
  `PARTY_ID` lacks its own constraint. MariaDB also reports error 1005 for that duplicate name.

## Workloads

The recorded [workload](workloads/README.md) run ([measurements.json](workloads/measurements.json)) used a Ryzen 9
9900X, Linux x86-64 and PostgreSQL 18.6.
