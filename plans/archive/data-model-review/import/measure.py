"""Repeat the Step 1 PostgreSQL workloads on the period-ID model. Run from the framework root."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "baseline/workloads"))
import measure as baseline

if __name__ == "__main__":
    # Give each period an ID. Keep observation time, generated data, result projections and checks unchanged.
    periods = baseline.INSERTS["user_group_member"]
    baseline.INSERTS["user_group_member"] = periods.replace(
        "(user_group_id,", "(user_group_member_id, user_group_id,"
    ).replace("SELECT CASE", "SELECT 'WGM'||n, CASE")
    baseline.main()
