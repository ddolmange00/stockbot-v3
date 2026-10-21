# Shared by the ops buttons (opsbuttons\ops-common.ps1) and the deploy script's -Rollback (deploy-20261006.ps1): the
# paper accounts' holdings and working orders, before anything takes the stack down or restores its databases.
# Lives beside the deploy script so both layouts find it: the repository (scripts\ops\deploy\) and the admin-only
# pinned copy (C:\stock\bin\ops\deploy\, register-ops-tasks.ps1).
#
# Windows PowerShell 5.1, ASCII only.

# Fail-closed (review F-2, lead 46 2026-10-13): nothing unread is ever "no paper account".
# The accounts: every paper venue the deployment's shadow_config.json declares ("paper": one object or an array;
# absent = none) and every account the runner's paper_account_status.json names. The runner writes that file
# whenever a paper account is declared (shadow_config.rs RunnerPaper), so a declared account without it, a config or
# status file that cannot be read, or a database that cannot be read refuses.
# Holdings: open_positions rows with qty_raw <> 0 (a closed lot keeps its row at zero shares, packages.rs OPEN_LOTS)
# and open_orders rows not FILLED / CANCELLED / REJECTED (sealed orders keep their rows; UNKNOWN_RECOVERY counts as
# working), read from runtime.sqlite with mode=ro by the given python (outside the repository). The broker's own
# answer counts too: an execution_truth row whose position_qty is not zero is a holding even with no lot - 2026-10-21
# KR-PAPER-1 held 38 shares 068270 filled through daily-order reconciliation alone (unattributed, no lot), and the
# open_positions reading alone said "no holding".
# Returns the reason to refuse, or $null.
function Get-PaperHoldingReason([string]$StateDirWin, [string]$Python, [string]$ShadowConfig) {
    try { $cfg = [System.IO.File]::ReadAllText($ShadowConfig) | ConvertFrom-Json }
    catch { return ("the deployment's {0} could not be read ({1}) - not stopping blind" -f $ShadowConfig, $_.Exception.Message) }
    $declared = @(@($cfg.paper) | Where-Object { $_ } | ForEach-Object { [string]$_.account_id })
    $status = Join-Path $StateDirWin 'paper_account_status.json'
    $named = @()
    if (Test-Path -LiteralPath $status) {
        try { $doc = [System.IO.File]::ReadAllText($status) | ConvertFrom-Json }
        catch { return ("{0} could not be read ({1}) - not stopping blind" -f $status, $_.Exception.Message) }
        $rows = @(@($doc.accounts) | Where-Object { $_ })
        $named = @($rows | ForEach-Object { [string]$_.account_id })
        $flagged = @($rows | Where-Object { $_.reason_code -eq 'PAPER_ACCOUNT_HOLDINGS_PRESENT' } | ForEach-Object { $_.account_id })
        if ($flagged.Count -gt 0) { return ("paper account(s) {0}: the broker shows holdings (PAPER_ACCOUNT_HOLDINGS_PRESENT)" -f ($flagged -join ', ')) }
    } elseif ($declared.Count -gt 0) {
        return ("paper account(s) {0} declared in {1} but {2} is missing - the runner's paper state is unknown; not stopping blind" -f ($declared -join ', '), $ShadowConfig, $status)
    }
    $accounts = @(@($declared) + @($named) | Sort-Object -Unique)
    if ($accounts.Count -eq 0) { return $null }
    foreach ($a in $accounts) { if ($a -notmatch '^[A-Za-z0-9_-]+$') { return "an unexpected paper account id '$a' - not stopping blind" } }
    $list = ($accounts | ForEach-Object { "'$_'" }) -join ','
    $db = (Join-Path $StateDirWin 'runtime.sqlite').Replace('\', '/')
    # The ids go in as a Python literal (checked above): Windows PowerShell 5.1 strips the quotes of a native
    # argument, so a JSON argument would not survive.
    $code = @"
import json, sqlite3
c = sqlite3.connect("file:${db}?mode=ro", uri=True)
acc = [$list]
q = ",".join("?" * len(acc))
pos = c.execute(f"SELECT account_id, count(*) FROM open_positions WHERE account_id IN ({q}) AND qty_raw <> 0 GROUP BY 1", acc).fetchall()
odr = c.execute(f"SELECT account_id, count(*) FROM open_orders WHERE account_id IN ({q}) AND state NOT IN ('FILLED', 'CANCELLED', 'REJECTED') GROUP BY 1", acc).fetchall()
brk = c.execute(f"SELECT account_id, count(*) FROM execution_truth WHERE account_id IN ({q}) AND COALESCE(json_extract(evidence_json, '$.position_qty.raw'), 0) <> 0 GROUP BY 1", acc).fetchall()
seen = {a for a, _ in pos}
pos = pos + [[a, n] for a, n in brk if a not in seen]
print(json.dumps({"positions": pos, "orders": odr}))
"@
    try {
        $out = ($code | & $Python -I - 2>&1 | Out-String).Trim()
        $rc = $LASTEXITCODE
    } catch { return ("the paper accounts' holdings could not be read ({0}) - not stopping blind" -f $_.Exception.Message) }
    if ($rc -ne 0) { return "the paper accounts' holdings could not be read ($out) - not stopping blind" }
    try { $r = $out | ConvertFrom-Json }
    catch { return "the paper accounts' holdings could not be read ($out) - not stopping blind" }
    # Each row is [account_id, count].
    $fmt = { param($rows) (@($rows) | Where-Object { $_ } | ForEach-Object { "{0} x{1}" -f $_[0], $_[1] }) -join ', ' }
    $pos = & $fmt $r.positions
    $odr = & $fmt $r.orders
    if ($pos -or $odr) {
        return ("paper account holdings or working orders present (positions: {0}; working orders: {1}) - a stop would halt their protective exits; kill first" -f $(if ($pos) { $pos } else { 'none' }), $(if ($odr) { $odr } else { 'none' }))
    }
    return $null
}
