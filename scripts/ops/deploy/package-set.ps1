<#
  deploy-20261006.ps1 step o's package set, dot-sourced by that script and by the DB-copy rehearsal
  (docs\research\2026-10-11-shadow-readiness\rehearse.ps1), so the rehearsal edits the operator file and runs the
  registry sequence exactly as the deploy does.

  The caller defines Log, Fail, Assert and Invoke-Change (deploy-20261006.ps1: under -WhatIf every change is printed
  instead of made and a failed check is logged). Nothing here writes a file: the operator text comes back for the
  caller to write, and the registry changes only through `stockctl packages`.

  Windows PowerShell 5.1 and PowerShell 7. ASCII only.
#>

# A native program; stderr captured as text (no NativeCommandError under 'Stop').
function Invoke-PackageSetNative([string]$FilePath, [string[]]$ArgumentList) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $lines = @(& $FilePath @ArgumentList 2>&1 | ForEach-Object { "$_" })
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    return [pscustomobject]@{ ExitCode = $code; Lines = $lines; Text = ($lines -join "`n") }
}

# '<strategy>@<version>' names -> the targets: strategy, version, 'strategy@version', the package's repository path and
# its strategy.toml (forward slashes, as deploy.toml names it). Refused: a name that is not a strategy id at a semantic
# version, a strategy named twice (the registry deploys one package per strategy), a strategy both set and retired.
function Resolve-PackageTargets([string[]]$Names, [string[]]$Retire, [string]$Repo) {
    $seen = @{}
    $targets = @()
    foreach ($name in @($Names)) {
        $m = [regex]::Match($name, '^(?<s>[A-Z][A-Z0-9_]*)@(?<v>\d+\.\d+\.\d+)$')
        if (-not $m.Success) { Fail "package set: '$name' is not <STRATEGY_ID>@<major.minor.patch>" }
        $s = $m.Groups['s'].Value
        $v = $m.Groups['v'].Value
        if ($seen.ContainsKey($s)) { Fail "package set: $s is named twice - the registry deploys one package per strategy" }
        if (@($Retire) -ccontains $s) { Fail "package set: $s is both in the set and retired" }
        $seen[$s] = $true
        $rel = 'strategies/packages/{0}/{1}' -f $s, $v
        $targets += [pscustomobject]@{
            Strategy = $s; Version = $v; Target = "$s@$v"; Rel = $rel
            Source   = (Join-Path $Repo ($rel + '/strategy.toml')).Replace('\', '/')
        }
    }
    if ($targets.Count -eq 0) { Fail 'package set: no package named' }
    return $targets
}

# What a strategy.toml declares: one entry per [[data_contract.required]] / [[data_contract.optional]] table - its
# capability, whether it is optional, its authority and its max_staleness_ms (strategies/schema/strategy_package.v1.json).
function Get-PackageDeclarations([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { Fail "missing $Path" }
    $text = [System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8)
    $heads = [regex]::Matches($text, '(?m)^[ \t]*\[\[data_contract\.(?<kind>required|optional)\]\][ \t]*(?:#[^\r\n]*)?\r?$')
    foreach ($h in $heads) {
        $rest = $text.Substring($h.Index + $h.Length)
        $next = [regex]::Match($rest, '(?m)^[ \t]*\[')
        $block = if ($next.Success) { $rest.Substring(0, $next.Index) } else { $rest }
        $c = [regex]::Match($block, '(?m)^[ \t]*capability[ \t]*=[ \t]*"(?<c>[^"]+)"')
        $s = [regex]::Match($block, '(?m)^[ \t]*max_staleness_ms[ \t]*=[ \t]*(?<n>[0-9_]+)')
        $a = [regex]::Match($block, '(?m)^[ \t]*authority[ \t]*=[ \t]*"(?<a>[^"]+)"')
        if (-not $c.Success) { Fail "${Path}: a data_contract entry names no capability" }
        [pscustomobject]@{
            Capability     = $c.Groups['c'].Value
            Optional       = ($h.Groups['kind'].Value -ceq 'optional')
            Authority      = $(if ($a.Success) { $a.Groups['a'].Value } else { $null })
            MaxStalenessMs = $(if ($s.Success) { [int64]($s.Groups['n'].Value.Replace('_', '')) } else { $null })
        }
    }
}

# The capabilities the host derives - deploy.rs `plan` reads derive::DERIVED_CAPABILITIES, then derive_acc's, then
# derive_regime's - from the
# release's own source, so a derived fact added later is followed; a source this cannot read stops the step.
function Get-DerivedVocabulary([string]$Repo, [string]$Rev) {
    $vocabulary = New-Object System.Collections.Generic.List[string]
    foreach ($file in @('rust/stock-host/src/composition/derive.rs', 'rust/stock-host/src/composition/derive_acc.rs',
                        'rust/stock-host/src/composition/derive_regime.rs')) {
        $src = Invoke-PackageSetNative 'git' @('-C', $Repo, 'show', "${Rev}:$file")
        if ($src.ExitCode -ne 0) { Fail "cannot read $file at ${Rev}: $($src.Text)" }
        $consts = @{}
        foreach ($m in [regex]::Matches($src.Text, 'pub const (?<n>[A-Z0-9_]+): &str = "(?<v>[^"]+)";')) {
            $consts[$m.Groups['n'].Value] = $m.Groups['v'].Value
        }
        $list = [regex]::Match($src.Text, 'pub const DERIVED_CAPABILITIES: \[&str; (?<k>\d+)\] = \[(?<body>[^\]]*)\];')
        if (-not $list.Success) { Fail "no DERIVED_CAPABILITIES in $file at $Rev" }
        $names = @($list.Groups['body'].Value -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
        if ($names.Count -ne [int]$list.Groups['k'].Value) {
            Fail "$file at ${Rev}: DERIVED_CAPABILITIES lists $($names.Count) names for [&str; $($list.Groups['k'].Value)]"
        }
        foreach ($n in $names) {
            if (-not $consts.ContainsKey($n)) { Fail "$file at ${Rev}: DERIVED_CAPABILITIES names $n, not a &str constant of the file" }
            $vocabulary.Add($consts[$n])
        }
    }
    if (-not ($vocabulary -ccontains 'FEATURE.atr_14')) { Fail 'the derived vocabulary has no FEATURE.atr_14 (deploy.rs binds it whatever the packages declare)' }
    return ,$vocabulary
}

# What deploy init binds for these declarations (deploy.rs `plan`): OHLCV.S1 always; OHLCV.M1 when the operator file
# states it (the tiered tape); every other declared bar timeframe; OHLCV.D1 always (FEATURE.atr_14, read by the host's
# discovery planner and position manager, is derived whatever the packages declare, and a derived fact needs the daily
# feed); OHLCV.W1 when declared or STRUCTURE.ZONES or STRUCTURE.CONFLUENCE is derived (both read the weekly lane);
# every declared capability the host derives, in the
# vocabulary's order; STRUCTURE.SETUPS_M15 (B v1, 02 dc230940e) when the operator file states it and STRUCTURE.SETUPS
# is derived - no package declares it, so a stated table is kept, never removed as unbound. A declared capability the
# host does not produce (SECTOR_RS.MAP) is bound to nothing: deploy init reports it and it takes no table.
function Get-BoundCapabilities([string[]]$Declared, [string[]]$Derivable, [bool]$MinutesStated, [bool]$IntradaySetupsStated = $false) {
    $timeframes = @('S1', 'M1', 'M5', 'M15', 'M30', 'H1', 'D1', 'W1')   # stock-domain arrow_schema.rs Timeframe
    $bars = @(@($Declared) | Where-Object { $_.StartsWith('OHLCV.') } | ForEach-Object { $_.Substring(6) } |
              Where-Object { $timeframes -ccontains $_ })
    $derived = @(@($Derivable) | Where-Object {
        $_ -ceq 'FEATURE.atr_14' -or @($Declared) -ccontains $_ -or
        ($_ -ceq 'STRUCTURE.SETUPS_M15' -and $IntradaySetupsStated -and @($Declared) -ccontains 'STRUCTURE.SETUPS')
    })
    $bound = New-Object System.Collections.Generic.List[string]
    $bound.Add('OHLCV.S1')
    if ($MinutesStated) { $bound.Add('OHLCV.M1') }
    foreach ($tf in $timeframes) {
        if (@('S1', 'D1', 'W1') -ccontains $tf) { continue }
        if ($MinutesStated -and $tf -ceq 'M1') { continue }
        if ($bars -ccontains $tf) { $bound.Add("OHLCV.$tf") }
    }
    $bound.Add('OHLCV.D1')
    if ($bars -ccontains 'W1' -or $derived -ccontains 'STRUCTURE.ZONES' -or $derived -ccontains 'STRUCTURE.CONFLUENCE' -or
        $derived -ccontains 'STRUCTURE.TIERS') {
        $bound.Add('OHLCV.W1')
    }
    foreach ($d in $derived) { $bound.Add($d) }
    return ,$bound
}

# The capability tables step o states itself (deploy init refuses an unstated bound capability and defaults none of
# these: they are the operator's statements, reviewed by lead 97 2026-10-11). For each: what the fact is (About), the
# table's keys but freshness_ns (Keys, provider first - written when the set binds the capability and deploy.toml has no
# table), and what a binding package uses it for (Notes, by strategy@version). Whenever the set binds one of them, its
# comment block is generated from the binding packages' own declarations and its freshness_ns is their
# max_staleness_ms, which must agree - a package that changes either later must not leave the table behind silently
# (lead 97 2026-10-11: a comment of the operator file that is not the fact is not left).
#   STRUCTURE.SETUPS (STR-31, plan/impl/STR-31-setups.md 1, "Clocks: as BREAKOUT"): host-derived from the daily lake
#   once per completed D1 bar (composition/derive.rs), carried on the daily provider like STRUCTURE.BREAKOUT.
#   STRUCTURE.CONFLUENCE (STR-32 1-1 L1): the level engine's bands, host-derived at each completed D1 bar and again at
#   each completed H1 bar (composition/derive.rs), carried on the daily provider like STRUCTURE.ZONES.
#   HIDDEN_GEM.GRADE (STRATEGY.md 3-2, composition/derive_acc.rs): ACC's grade, which S04 1.5.1 reads as its starter's
#   source axis (optional, CONFIRMATORY: strategies/packages/S04_SWING_BREAKOUT/1.5.1/strategy.toml).
function Get-CapabilityTemplates {
    $daily = @('freshness_clock = "EVENT"', 'class = "NEW_ENTRY"', 'budget_priority = "REQUIRED_LIVE_TRUTH"',
               'timestamp_semantics = "exchange_event_time"', 'revision_policy = "append_revision"')
    $templates = [ordered]@{}
    $templates['STRUCTURE.SETUPS'] = [pscustomobject]@{
        About = 'STRUCTURE.SETUPS (STR-31, plan/impl/STR-31-setups.md 1): the setup catalogue, host-derived from the daily lake once per completed D1 bar (composition/derive.rs), carried on the daily provider like the other host-derived daily facts.'
        Keys  = @('provider = "LAKE_D1"') + $daily
        Notes = @{}
    }
    $templates['STRUCTURE.CONFLUENCE'] = [pscustomobject]@{
        About = 'STRUCTURE.CONFLUENCE (STR-32 1-1 L1): the level engine''s support/resistance bands around price, host-derived at each completed D1 bar and again with the H1 zones at each completed H1 bar (composition/derive.rs), carried on the daily provider like STRUCTURE.ZONES; display and ordering only until measured.'
        Keys  = @('provider = "LAKE_D1"') + $daily
        Notes = @{}
    }
    $templates['STRUCTURE.TIERS'] = [pscustomobject]@{
        About = 'STRUCTURE.TIERS (STR-32 0-3 1): the short (M15), middle (H1) and long (D1, W1) structure and how they line up, host-derived at each completed D1 bar and again at each completed M15 or H1 bar (composition/derive_tiers.rs), carried on the daily provider like STRUCTURE.ZONES.'
        Keys  = @('provider = "LAKE_D1"') + $daily
        Notes = @{}
    }
    $templates['REGIME.COMPOSITE'] = [pscustomobject]@{
        About = 'REGIME.COMPOSITE (STR-32 0-2 market axis): the market regime over the benchmark''s D1 lane (trend, posture, volatility, composite; composition/derive_regime.rs), carried on the daily provider like the other host-derived daily facts.'
        Keys  = @('provider = "LAKE_D1"') + $daily
        Notes = @{}
    }
    $templates['BREADTH.INTERNALS'] = [pscustomobject]@{
        About = 'BREADTH.INTERNALS (STR-32 0-2 market axis): the market breadth over the deployment universe''s D1 lanes (A/D, MA 20/50/200, 52-week highs/lows; composition/derive_regime.rs), carried on the daily provider like the other host-derived daily facts.'
        Keys  = @('provider = "LAKE_D1"') + $daily
        Notes = @{}
    }
    $templates['HIDDEN_GEM.GRADE'] = [pscustomobject]@{
        About = 'HIDDEN_GEM.GRADE (STRATEGY.md 3-2): the host grades HIDDEN_GEM from paths.acc_inputs (composition/derive_acc.rs), carried on the daily provider like the other host-derived daily facts.'
        Keys  = @('provider = "LAKE_D1"') + $daily
        Notes = @{
            'S04_SWING_BREAKOUT@1.5.1' = 'the starter''s source axis only, its candidates come from the setup discovery - STRATEGY.md 3-5: confirms, never originates'
            'S04_SWING_BREAKOUT@1.6.0' = 'the starter''s source axis only, its candidates come from the setup discovery - STRATEGY.md 3-5: confirms, never originates'
            'S04_SWING_BREAKOUT@1.6.1' = 'the starter''s source axis only, its candidates come from the setup discovery - STRATEGY.md 3-5: confirms, never originates'
            'S04_SWING_BREAKOUT@1.6.2' = 'the starter''s source axis only, its candidates come from the setup discovery - STRATEGY.md 3-5: confirms, never originates'
        }
    }
    # OHLCV.M5 (STR-32 WP2 confirm_tf, lead 46 / c2 2026-10-13): a bar lane deploy init builds for a declared intraday
    # timeframe - KR rolled up from the M1 tape (boot_document puts the OHLCV.M1 table's provider on the route), US from the
    # S1 socket prints; stated on KIS_WS like the M15 / M30 / H1 tables. Six packages declare it optional, 450000 ms.
    $templates['OHLCV.M5'] = [pscustomobject]@{
        About = 'OHLCV.M5 (STR-32 WP2): the five-minute bar lane the confirm kernel reads (entry.confirm_tf), rolled up by the host from the M1 tape (KR) or the socket prints (US) like the M15 lane; optional for every declaring package, a missing lane leaves only that candidate unjudged.'
        Keys  = @('provider = "KIS_WS"') + $daily
        Notes = @{}
    }
    return $templates
}

# 35100000000000 -> '35_100_000_000_000' (the operator file's digit grouping; -Separator ',' for prose).
function Format-TomlInteger([int64]$Value, [string]$Separator = '_') {
    $digits = $Value.ToString([System.Globalization.CultureInfo]::InvariantCulture)
    $out = New-Object System.Text.StringBuilder
    for ($i = 0; $i -lt $digits.Length; $i++) {
        if ($i -gt 0 -and $digits[$i - 1] -ne '-' -and (($digits.Length - $i) % 3) -eq 0) { [void]$out.Append($Separator) }
        [void]$out.Append($digits[$i])
    }
    return $out.ToString()
}

# A managed capability table's comment block: what the fact is, who binds it and how (each binding package's own
# declaration: required or optional, authority, and the template's note for it), and where its freshness_ns comes
# from - '# ' lines wrapped under 118 columns, deterministic for the same declarations (so re-running changes nothing).
function Get-CapabilityComment([string]$Id, $Template, $Binders, [int64]$MaxStalenessMs) {
    $groups = [ordered]@{}
    foreach ($b in @($Binders)) {
        $note = if ($Template.Notes.ContainsKey($b.Package)) { ': ' + $Template.Notes[$b.Package] } else { '' }
        $key = '{0}, {1}{2}' -f $(if ($b.Optional) { 'optional' } else { 'required' }), $(if ($b.Authority) { $b.Authority } else { 'no authority stated' }), $note
        if (-not $groups.Contains($key)) { $groups[$key] = New-Object System.Collections.Generic.List[string] }
        $groups[$key].Add($b.Package)
    }
    $clauses = @(foreach ($key in $groups.Keys) {
        $names = @($groups[$key])
        if ($names.Count -eq 1) { '{0} ({1})' -f $names[0], $key } else { '{0} (each {1})' -f ($names -join ', '), $key }
    })
    $text = '{0} Bound by {1}; freshness_ns = {2} max_staleness_ms ({3} ms). Comment written by deploy-20261006.ps1 step o (package-set.ps1).' -f
            $Template.About, ($clauses -join '; '), $(if (@($Binders).Count -eq 1) { 'its' } else { 'their' }), (Format-TomlInteger $MaxStalenessMs ',')
    $lines = New-Object System.Collections.Generic.List[string]
    $line = '#'
    foreach ($word in ($text -split ' ' | Where-Object { $_ })) {
        if ($line.Length + 1 + $word.Length -gt 118 -and $line -ne '#') { $lines.Add($line); $line = '#' }
        $line = $line + ' ' + $word
    }
    if ($line -ne '#') { $lines.Add($line) }
    return ,$lines
}

function Get-PackageSetLineBody([string]$Line) { return $Line.TrimEnd([char[]]"`r`n") }

# The tables of the operator file (lines with their own endings): header line, the first line of the comment block
# right above it, its last key line; a capabilities table's id and provider, a providers table's name.
function Get-PackageSetTables($Lines) {
    $headers = New-Object System.Collections.Generic.List[int]
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        if ((Get-PackageSetLineBody $Lines[$i]) -match '^[ \t]*\[\[?[^\[\],]+\]\]?[ \t]*(#.*)?$') { $headers.Add($i) }
    }
    for ($k = 0; $k -lt $headers.Count; $k++) {
        $at = $headers[$k]
        $next = if ($k + 1 -lt $headers.Count) { $headers[$k + 1] } else { $Lines.Count }
        $last = $at
        for ($i = $at + 1; $i -lt $next; $i++) {
            if ((Get-PackageSetLineBody $Lines[$i]) -notmatch '^[ \t]*(#.*)?$') { $last = $i }
        }
        $first = $at
        while ($first -gt 0 -and (Get-PackageSetLineBody $Lines[$first - 1]) -match '^[ \t]*#') { $first-- }
        $head = Get-PackageSetLineBody $Lines[$at]
        $cap = [regex]::Match($head, '^[ \t]*\[capabilities\."(?<id>[^"]+)"\][ \t]*(#.*)?$')
        if (-not $cap.Success -and $head -match '^[ \t]*\[capabilities[.\]]') { Fail "deploy.toml: a capabilities table this cannot read: $head" }
        $prov = [regex]::Match($head, '^[ \t]*\[providers\.(?:"(?<q>[^"]+)"|(?<p>[A-Za-z0-9_-]+))\][ \t]*(#.*)?$')
        $provider = $null
        if ($cap.Success) {
            for ($i = $at + 1; $i -le $last; $i++) {
                $pm = [regex]::Match((Get-PackageSetLineBody $Lines[$i]), '^[ \t]*provider[ \t]*=[ \t]*"(?<p>[^"]+)"')
                if ($pm.Success) { $provider = $pm.Groups['p'].Value }
            }
        }
        [pscustomobject]@{
            Header        = $at
            First         = $first
            Last          = $last
            Capability    = $(if ($cap.Success) { $cap.Groups['id'].Value } else { $null })
            Provider      = $provider
            ProviderTable = $(if ($prov.Success) { if ($prov.Groups['q'].Success) { $prov.Groups['q'].Value } else { $prov.Groups['p'].Value } } else { $null })
        }
    }
}

# deploy.toml for the set. In the packages array each set strategy names its target (re-versioned in place, or
# appended), a retired strategy's line goes, every other line stays. Then the [capabilities] tables are made exactly
# what deploy init binds for the resulting packages (Get-BoundCapabilities): a table nothing binds goes (deploy.rs
# refuses one: "capabilities states what the deployment does not bind"), with the comment block right above it, and
# a bound capability without one is written from Get-CapabilityTemplates (deploy.rs refuses it unstated) after the
# last capabilities table, its freshness_ns = the declaring packages' max_staleness_ms, which must agree; the
# [providers] tables must then be exactly the providers those tables name (deploy.rs refuses otherwise - not edited
# here). -NoReconcile leaves the tables alone and stops when they differ. Every check runs before the caller writes.
# Returns the text, whether it changed, the lines to log, the package list, and the tables added and removed.
function Edit-PackageSetOperatorText {
    param([string]$Text, $Targets, [string[]]$Retire, [string[]]$Derivable, $Templates, [switch]$NoReconcile)
    $Targets = @($Targets)
    $Retire = @($Retire | Where-Object { $_ })
    $nl = if ($Text.Contains("`r`n")) { "`r`n" } else { "`n" }
    $lines = New-Object System.Collections.Generic.List[string]
    foreach ($piece in [regex]::Split($Text, '(?<=\n)')) { if ($piece.Length -gt 0) { $lines.Add($piece) } }
    $report = New-Object System.Collections.Generic.List[string]

    # 1. the packages array
    $open = @(for ($i = 0; $i -lt $lines.Count; $i++) {
        if ((Get-PackageSetLineBody $lines[$i]) -match '^[ \t]*packages[ \t]*=[ \t]*\[[ \t]*(#.*)?$') { $i }
    })
    if ($open.Count -ne 1) { Fail "deploy.toml: expected one 'packages = [' line (one package per line below it), found $($open.Count)" }
    $close = -1
    for ($i = $open[0] + 1; $i -lt $lines.Count; $i++) {
        if ((Get-PackageSetLineBody $lines[$i]) -match '^[ \t]*\][ \t]*(#.*)?$') { $close = $i; break }
    }
    if ($close -lt 0) { Fail 'deploy.toml: the packages array is not closed' }
    $pkgLine = '^(?<indent>[ \t]*)''(?<path>[^'']*/strategies/packages/(?<s>[^/'']+)/(?<v>[^/'']+)/strategy\.toml)''[ \t]*,?[ \t]*(?<comment>#.*)?$'
    $body = New-Object System.Collections.Generic.List[string]
    $members = New-Object System.Collections.Generic.List[object]
    $seen = @{}
    $indent = $null
    for ($i = $open[0] + 1; $i -lt $close; $i++) {
        $line = $lines[$i]
        $text1 = Get-PackageSetLineBody $line
        if ($text1 -match '^[ \t]*(#.*)?$') { $body.Add($line); continue }
        $m = [regex]::Match($text1, $pkgLine)
        if (-not $m.Success) { Fail "deploy.toml packages: a line this cannot read: $text1" }
        if ($null -eq $indent) { $indent = $m.Groups['indent'].Value }
        $s = $m.Groups['s'].Value
        $v = $m.Groups['v'].Value
        $path = $m.Groups['path'].Value
        if ($seen.ContainsKey($s)) { Fail "deploy.toml packages: $s is named twice" }
        $seen[$s] = $true
        $ending = $line.Substring($text1.Length)
        if ($ending -eq '') { $ending = $nl }
        if ($Retire -ccontains $s) { $report.Add("deploy.toml packages: - $s@$v (retired)"); continue }
        $t = @($Targets | Where-Object { $_.Strategy -ceq $s })
        if ($t.Count -gt 0) {
            if ($path -ceq $t[0].Source) {
                $body.Add($line)
            } else {
                $comment = if ($m.Groups['comment'].Success) { ' ' + $m.Groups['comment'].Value } else { '' }
                $body.Add(("{0}'{1}',{2}{3}" -f $m.Groups['indent'].Value, $t[0].Source, $comment, $ending))
                if ($v -cne $t[0].Version) { $report.Add("deploy.toml packages: $s $v -> $($t[0].Version)") }
                else { $report.Add("deploy.toml packages: $s@$v $path -> $($t[0].Source)") }
            }
            $members.Add([pscustomobject]@{ Id = $t[0].Target; Path = $t[0].Source })
        } else {
            $body.Add($line)
            $members.Add([pscustomobject]@{ Id = "$s@$v"; Path = $path })
        }
    }
    if ($null -eq $indent) { $indent = '  ' }
    foreach ($t in $Targets) {
        if ($seen.ContainsKey($t.Strategy)) { continue }
        $body.Add(("{0}'{1}',{2}" -f $indent, $t.Source, $nl))
        $report.Add("deploy.toml packages: + $($t.Target)")
        $members.Add([pscustomobject]@{ Id = $t.Target; Path = $t.Source })
    }
    if ($members.Count -eq 0) { Fail 'deploy.toml packages: the set leaves no package' }
    $lines.RemoveRange($open[0] + 1, $close - $open[0] - 1)
    $lines.InsertRange($open[0] + 1, $body)
    $report.Add("deploy.toml packages: $(($members | ForEach-Object { $_.Id }) -join ' ')")

    # 2. the capability tables
    $declared = New-Object System.Collections.Generic.List[object]
    foreach ($member in $members) {
        foreach ($d in @(Get-PackageDeclarations $member.Path)) {
            $declared.Add([pscustomobject]@{ Package = $member.Id; Capability = $d.Capability; Optional = $d.Optional
                                             Authority = $d.Authority; MaxStalenessMs = $d.MaxStalenessMs })
        }
    }
    $declaredIds = @($declared | ForEach-Object { $_.Capability })
    $tables = @(Get-PackageSetTables $lines)
    $stated = @($tables | Where-Object { $_.Capability } | ForEach-Object { $_.Capability })
    $bound = Get-BoundCapabilities $declaredIds $Derivable ($stated -ccontains 'OHLCV.M1') ($stated -ccontains 'STRUCTURE.SETUPS_M15')
    $added = @($bound | Where-Object { $stated -cnotcontains $_ })
    $removed = @($stated | Where-Object { $bound -cnotcontains $_ })
    $report.Add("capabilities the packages bind (deploy.rs plan): $($bound -join ' ')")
    $unbound = @($declared | Where-Object { $bound -cnotcontains $_.Capability } | ForEach-Object { '{0} {1}' -f $_.Package, $_.Capability })
    if ($unbound.Count -gt 0) { $report.Add("declared, produced by nothing (deploy init reports them; no table): $($unbound -join ', ')") }
    if ($NoReconcile) {
        if ($added.Count -gt 0 -or $removed.Count -gt 0) {
            Fail ("deploy.toml's capability tables are not what the set binds (deploy init would refuse them) and -NoCapabilityReconcile leaves them: add {0}; remove {1}" -f
                  $(if ($added.Count) { $added -join ', ' } else { 'none' }), $(if ($removed.Count) { $removed -join ', ' } else { 'none' }))
        }
    } else {
        # the managed tables the set binds (Get-CapabilityTemplates): freshness from the binding packages, which must
        # agree, and the comment block from their declarations
        $managed = [ordered]@{}
        foreach ($id in @($bound | Where-Object { $Templates.Contains($_) })) {
            $binders = @($declared | Where-Object { $_.Capability -ceq $id })
            $ms = @($binders | Where-Object { $null -ne $_.MaxStalenessMs })
            $values = @($ms | ForEach-Object { $_.MaxStalenessMs } | Sort-Object -Unique)
            if ($values.Count -eq 0) { Fail "the set binds $id and no package states its max_staleness_ms: its freshness_ns cannot be derived" }
            if ($values.Count -gt 1) {
                Fail ("the packages disagree on {0}'s max_staleness_ms ({1}): one freshness_ns cannot be stated for them" -f $id,
                      (($ms | ForEach-Object { '{0} {1}' -f $_.Package, $_.MaxStalenessMs }) -join ', '))
            }
            $managed[$id] = [pscustomobject]@{
                Binders = $binders; MaxStalenessMs = [int64]$values[0]; Freshness = (Format-TomlInteger ([int64]$values[0] * 1000000))
                Comment = (Get-CapabilityComment $id $Templates[$id] $binders ([int64]$values[0]))
            }
        }
        foreach ($table in @($tables | Where-Object { $_.Capability -and $removed -ccontains $_.Capability } | Sort-Object First -Descending)) {
            $lines.RemoveRange($table.First, $table.Last - $table.First + 1)
            $at = $table.First
            if ($at -gt 0 -and $at -lt $lines.Count -and (Get-PackageSetLineBody $lines[$at - 1]) -match '^[ \t]*$' -and
                (Get-PackageSetLineBody $lines[$at]) -match '^[ \t]*$') { $lines.RemoveAt($at) }
        }
        if ($removed.Count -gt 0) { $report.Add("capability tables removed (bound by none of the packages): $($removed -join ' ')") }
        # a managed table deploy.toml keeps: its freshness_ns and its comment block restated when they differ (from the
        # bottom up, so the lines above keep their indices)
        foreach ($table in @(Get-PackageSetTables $lines | Where-Object { $_.Capability -and $managed.Contains($_.Capability) } | Sort-Object Header -Descending)) {
            $m = $managed[$table.Capability]
            $what = New-Object System.Collections.Generic.List[string]
            $found = $false
            for ($i = $table.Header + 1; $i -le $table.Last; $i++) {
                $text1 = Get-PackageSetLineBody $lines[$i]
                $f = [regex]::Match($text1, '^(?<pre>[ \t]*freshness_ns[ \t]*=[ \t]*)(?<v>[0-9_]+)(?<post>.*)$')
                if (-not $f.Success) { continue }
                $found = $true
                if ($f.Groups['v'].Value.Replace('_', '') -cne $m.Freshness.Replace('_', '')) {
                    $lines[$i] = $f.Groups['pre'].Value + $m.Freshness + $f.Groups['post'].Value + $lines[$i].Substring($text1.Length)
                    $what.Add("freshness_ns $($f.Groups['v'].Value) -> $($m.Freshness)")
                }
            }
            if (-not $found) { Fail "deploy.toml: the $($table.Capability) table states no freshness_ns" }
            $current = @(for ($i = $table.First; $i -lt $table.Header; $i++) { Get-PackageSetLineBody $lines[$i] })
            if (($current -join "`n") -cne (@($m.Comment) -join "`n")) {
                if ($table.Header -gt $table.First) { $lines.RemoveRange($table.First, $table.Header - $table.First) }
                $lines.InsertRange($table.First, [string[]]@(@($m.Comment) | ForEach-Object { $_ + $nl }))
                $what.Add('comment from its binding packages')
            }
            if ($what.Count -gt 0) { $report.Add("capability table restated: $($table.Capability) ($($what -join '; '))") }
        }
        if ($added.Count -gt 0) {
            $inserted = New-Object System.Collections.Generic.List[string]
            foreach ($id in $added) {
                if (-not $managed.Contains($id)) { Fail "the set binds $id and deploy.toml states no table for it - no template here: state it by hand (provider, freshness, class, budget, timestamps, revisions)" }
                $m = $managed[$id]
                $keys = @($Templates[$id].Keys)
                $inserted.Add($nl)
                foreach ($c in @($m.Comment)) { $inserted.Add($c + $nl) }
                $inserted.Add(('[capabilities."{0}"]' -f $id) + $nl)
                $inserted.Add($keys[0] + $nl)
                $inserted.Add("freshness_ns = $($m.Freshness)" + $nl)
                foreach ($k in @($keys | Select-Object -Skip 1)) { $inserted.Add($k + $nl) }
                $report.Add(("capability table added: {0} ({1}; freshness_ns {2} = max_staleness_ms {3} of {4})" -f $id, $keys[0], $m.Freshness,
                             $m.MaxStalenessMs, (($m.Binders | ForEach-Object { $_.Package }) -join ', ')))
            }
            $after = @(Get-PackageSetTables $lines | Where-Object { $_.Capability })
            if ($after.Count -eq 0) { Fail 'deploy.toml: no capabilities table to write the new ones after' }
            $last = ($after | Sort-Object Header | Select-Object -Last 1).Last
            if (-not $lines[$last].EndsWith("`n")) { $lines[$last] = $lines[$last] + $nl }
            $lines.InsertRange($last + 1, $inserted)
        }
    }

    # 3. the providers the capability tables name = the [providers] tables (deploy.rs)
    $final = @(Get-PackageSetTables $lines)
    $orphans = @($final | Where-Object { $_.Capability -and -not $_.Provider } | ForEach-Object { $_.Capability })
    if ($orphans.Count -gt 0) { Fail "deploy.toml: capability table(s) naming no provider: $($orphans -join ', ')" }
    $named = @($final | Where-Object { $_.Capability } | ForEach-Object { $_.Provider } | Sort-Object -Unique)
    $providers = @($final | Where-Object { $_.ProviderTable } | ForEach-Object { $_.ProviderTable } | Sort-Object -Unique)
    if (($named -join ' ') -cne ($providers -join ' ')) {
        Fail ("deploy.toml: the [providers] tables ({0}) are not the providers the capability tables name ({1}) - deploy init would refuse; state or remove them by hand" -f
              ($providers -join ', '), ($named -join ', '))
    }
    $out = -join $lines
    return [pscustomobject]@{
        Text = $out; Changed = ($out -cne $Text); Report = @($report); Members = @($members | ForEach-Object { $_.Id })
        Bound = @($bound); Added = $added; Removed = $removed
    }
}

# One `stockctl packages <verb>`: its JSON line (`{"verb":...,"ok":true,...}` or `{"ok":false,"reason":...}`,
# packages.rs `render`), parsed. A refusal comes back as it is, for the caller to judge.
function Invoke-PackagesCli([string]$Ctl, [string[]]$PackageArgs) {
    $r = Invoke-PackageSetNative $Ctl (@('packages') + $PackageArgs)
    $line = @($r.Lines | Where-Object { "$_".TrimStart().StartsWith('{') }) | Select-Object -Last 1
    if (-not $line) { return [pscustomobject]@{ ok = $false; reason = 'NO_JSON'; detail = $r.Text } }
    try { return ($line | ConvertFrom-Json) } catch { return [pscustomobject]@{ ok = $false; reason = 'BAD_JSON'; detail = $line } }
}

function Get-OpenCandidateCount($Handover) {
    $n = [int64]0
    foreach ($g in @($Handover.open_candidates)) { if ($g) { $n += [int64]$g.count } }
    return $n
}

# The activate set: every current member as it is, except a set strategy (its target ACTIVE - or, when the target is
# the deployed package already, its state as it is: step o does not lift a NO_NEW it did not set; a re-versioned
# strategy that still owns an open lot also keeps its deployed version, held NO_NEW beside the target - $Hold) and a
# retired one (RETIRED); a version the registry holds beside its strategy's member stays held (NO_NEW) unless it owns
# nothing now ($Drop, 'strategy@version'); then each set strategy no revision deploys yet, ACTIVE.
function Get-PackageSetTokens($Members, $Targets, [string[]]$Retire, [string[]]$Hold = @(), [string[]]$Drop = @()) {
    $tokens = New-Object System.Collections.Generic.List[string]
    $placed = @{}
    foreach ($m in @($Members)) {
        $strategy = [string]$m.strategy
        $s = $strategy.Split('@')[0]
        if ($m.held -eq $true) {
            if (@($Drop) -cnotcontains $strategy) { $tokens.Add(('{0}=NO_NEW' -f $strategy)) }
            continue
        }
        $t = @(@($Targets) | Where-Object { $_.Strategy -ceq $s })
        if ($t.Count -gt 0) {
            $placed[$s] = $true
            if ($strategy -ceq $t[0].Target) { $tokens.Add(('{0}={1}' -f $strategy, $m.state)) }
            else {
                if (@($Hold) -ccontains $strategy) { $tokens.Add(('{0}=NO_NEW' -f $strategy)) }
                $tokens.Add(('{0}=ACTIVE' -f $t[0].Target))
            }
        } elseif (@($Retire) -ccontains $s) {
            $tokens.Add(('{0}=RETIRED' -f $strategy))
        } else {
            $tokens.Add(('{0}={1}' -f $strategy, $m.state))
        }
    }
    foreach ($t in @($Targets)) { if (-not $placed.ContainsKey($t.Strategy)) { $tokens.Add(('{0}=ACTIVE' -f $t.Target)) } }
    return ,$tokens
}

# The registry to the set in one revision (packages.rs module doc, "Handing a strategy to a new version"). Read-only
# first: the active set, each target's handover and each retired strategy's. A target whose deployed version still
# owns an open lot is re-versioned with that version held NO_NEW beside it (FIX-1025 C6(c), owner 2026-10-25): the lot
# stays on the version it entered under and keeps its rules, the target takes the new entries - no supersession. A
# version the registry holds that owns nothing now leaves the set. Stops before any write when a retired strategy
# still owns an open lot (RETIRED is refused while one is open: the drain comes first, its runtime start is the
# owner's approval) or when open candidates belong to a version the set does not keep. Then one register of every
# unregistered target (a refusal of any source writes nothing), each re-versioned strategy's open candidates - when it
# owns no lot - closed SUPERSEDED by its target (refused while an entry is past its trigger or the runtime holds a
# working order), every changed target's handover read again (clear) and one activate - every other member as it was,
# the revision the one read first - checked against the list read back. A failure after a supersession says the
# runner must not start: the old versions are still the deployed ones and their candidates are closed. Returns the
# revisions and the members, or $null under -WhatIf (each change printed instead) and when nothing could be read.
function Invoke-PackageSetRegistry([string]$Ctl, [string]$StateDir, $Targets, [string[]]$Retire) {
    $Targets = @($Targets)
    $Retire = @($Retire | Where-Object { $_ })
    $list = Invoke-PackagesCli $Ctl @('list', $StateDir)
    Assert ($list.ok -eq $true) "stockctl packages list: $($list.reason) $($list.detail)"
    if ($list.ok -ne $true) { return $null }
    $members = @(if ($list.active) { @($list.active.members) | Where-Object { $_ } })
    $revision = if ($list.active) { [int64]$list.active.revision } else { [int64]0 }
    Log ("  registry revision {0}: {1}" -f $revision, $(if ($members.Count) { ($members | ForEach-Object { '{0}={1}{2}' -f $_.strategy, $_.state, $(if ($_.held -eq $true) { ' (held)' } else { '' }) }) -join ' ' } else { '(none)' }))

    $plans = @()
    $sweep = @()
    $hold = New-Object System.Collections.Generic.List[string]
    $drop = New-Object System.Collections.Generic.List[string]
    foreach ($t in $Targets) {
        $h = Invoke-PackagesCli $Ctl @('handover', $StateDir, $t.Target)
        Assert ($h.ok -eq $true) "stockctl packages handover $($t.Target): $($h.reason) $($h.detail)"
        if ($h.ok -ne $true) { return $null }
        $current = if ($h.current) { [string]$h.current.strategy } else { '' }
        $candidates = Get-OpenCandidateCount $h
        Log ("  handover {0}: deployed {1}{2}, open candidates {3}, open lots {4}, registered {5}" -f $t.Target,
             $(if ($current) { $current } else { '(none)' }), $(if ($h.current) { ' ' + $h.current.state } else { '' }), $candidates, $h.open_lots, $h.target_registered)
        foreach ($g in @($h.open_candidates)) { if ($g) { Log ("    open: {0} {1}{2} x{3}" -f $g.version, $g.state, $(if ($g.entry_state) { '/' + $g.entry_state } else { '' }), $g.count) } }
        # The versions the registry holds beside this strategy's member: kept while they own something, else left out.
        $kept = @()
        $heldLots = [int64]0
        $heldCandidates = [int64]0
        foreach ($held in @($h.held)) {
            if (-not $held) { continue }
            $heldLots += [int64]$held.open_lots
            $heldCandidates += [int64]$held.open_candidates
            if ([int64]$held.open_lots -eq 0 -and [int64]$held.open_candidates -eq 0) {
                Log "  held $($held.strategy): owns nothing now - leaves the set"
                $drop.Add([string]$held.strategy)
            } else {
                Log ("  held {0}: still owns {1} open lot(s) and {2} open candidate(s) - kept NO_NEW" -f $held.strategy, $held.open_lots, $held.open_candidates)
                $kept += ([string]$held.strategy).Split('@')[1]
            }
        }
        # What the deployed version itself owns (a lot whose pin names no package counts as its).
        $ownLots = [int64]$h.open_lots - $heldLots
        $ownCandidates = $candidates - $heldCandidates
        $kind = if ($current -ceq $t.Target) { 'deployed' } elseif ($current) { 'reversion' } else { 'new' }
        if ($kind -eq 'reversion' -and $ownLots -gt 0) { $kind = 'hold' }
        if ($kind -eq 'deployed') {
            if ([string]$h.current.state -cne 'ACTIVE') { Log "  WARNING $($t.Target) is deployed $($h.current.state): kept (step o does not lift a state it did not set)" }
        } elseif ($kind -eq 'hold') {
            Log ("  {0} owns {1} open lot(s) and {2} open candidate(s): held NO_NEW beside {3} - its lots keep its rules, {3} takes the new entries" -f
                 $current, $ownLots, $ownCandidates, $t.Target)
            $hold.Add($current)
        } elseif ($kind -eq 'new' -and $candidates -gt 0) {
            Fail "$($t.Strategy) has $candidates open candidate(s) and no deployed version - nothing in the registry was changed"
        }
        if ($kind -eq 'hold' -or ($kind -eq 'reversion' -and $ownCandidates -gt 0)) {
            # Every open candidate must stay on a version the set keeps: the deployed one (held, or superseded first)
            # or a held one.
            $versions = @($kept) + @($current.Split('@')[1])
            $foreign = @(@($h.open_candidates) | Where-Object { $_ -and $versions -cnotcontains [string]$_.version })
            if ($foreign.Count -gt 0) {
                Fail ("open {0} candidates of a version the set does not keep ({1}): {2} - nothing in the registry was changed" -f $t.Strategy, ($versions -join ', '),
                      (($foreign | ForEach-Object { '{0} x{1}' -f $_.version, $_.count }) -join ', '))
            }
        }
        $plans += [pscustomobject]@{ Target = $t; Kind = $kind; Current = $current; Candidates = $ownCandidates; Registered = [bool]$h.target_registered }
        if ($kind -eq 'deployed') {
            foreach ($held in @($h.held)) {
                if ($held -and [int64]$held.open_candidates -gt 0) { $sweep += [pscustomobject]@{ Held = [string]$held.strategy; By = $t.Version } }
            }
        }
    }
    # A version held NO_NEW for its lots enters none of its waiting candidates, and the runner still walks every one
    # of them each tick (owner 2026-10-26): they close SUPERSEDED by the deployed version. The lots, and every
    # candidate an order could touch, stay (packages.rs supersede). A refusal is a warning: the set and the runner's
    # start do not wait on it.
    foreach ($s in $sweep) {
        Invoke-Change ("stockctl packages supersede {0} {1} --by {2}" -f $StateDir, $s.Held, $s.By) {
            $sup = Invoke-PackagesCli $Ctl @('supersede', $StateDir, $s.Held, '--by', $s.By)
            if ($sup.ok -eq $true) {
                $groups = (@($sup.closed_groups) | Where-Object { $_ } | ForEach-Object {
                    '{0}{1} x{2}' -f $_.state, $(if ($_.entry_state) { '/' + $_.entry_state } else { '' }), $_.count }) -join ', '
                Log ("  held supersede: {0} waiting candidate(s) of {1} closed SUPERSEDED by {2} ({3}); {4} kept open (an order or a lot could touch them); {5} linked by an earlier run" -f
                     $sup.closed, $s.Held, $sup.by, $(if ($groups) { $groups } else { 'none' }), $sup.kept_open, $sup.previously_superseded)
            } else {
                Log ("  WARNING held supersede {0}: {1} {2} - its waiting candidates stay open (NO_NEW: they enter nothing)" -f $s.Held, $sup.reason, $sup.detail)
            }
        }
    }
    $retiring = @()
    foreach ($s in $Retire) {
        $m = @($members | Where-Object { ([string]$_.strategy).Split('@')[0] -ceq $s })
        if ($m.Count -eq 0) { Log "  retire ${s}: not deployed"; continue }
        if ([string]$m[0].state -ceq 'RETIRED') { Log "  retire ${s}: $($m[0].strategy) is RETIRED already"; continue }
        $h = Invoke-PackagesCli $Ctl @('handover', $StateDir, [string]$m[0].strategy)
        Assert ($h.ok -eq $true) "stockctl packages handover $($m[0].strategy): $($h.reason) $($h.detail)"
        if ($h.ok -ne $true) { return $null }
        $candidates = Get-OpenCandidateCount $h
        Log ("  retire {0}: deployed {1}, open candidates {2}, open lots {3}" -f $m[0].strategy, $m[0].state, $candidates, $h.open_lots)
        if ([int64]$h.open_lots -gt 0) {
            Fail ("{0} owns {1} open lot(s): RETIRED is refused while a lot is open (packages.rs) - the drain comes first (NO_NEW, then a runtime start: the owner's approval); nothing in the registry was changed" -f $m[0].strategy, $h.open_lots)
        }
        if ($candidates -gt 0) { Log "  WARNING $($m[0].strategy) RETIRED with $candidates open candidate(s): the registry admits it (its gate counts lots); a RETIRED package is never ready (composition/scan.rs), so they enter nothing" }
        $retiring += $m[0]
    }
    $changing = @($plans | Where-Object { $_.Kind -ne 'deployed' })
    if ($changing.Count -eq 0 -and $retiring.Count -eq 0 -and $drop.Count -eq 0) {
        Log "  registry: every target is deployed and nothing is left to retire (revision $revision)"
        return [pscustomobject]@{ Previous = $revision; Revision = $revision; Members = @($members | ForEach-Object { '{0}={1}' -f $_.strategy, $_.state }); Changed = $false }
    }

    $unregistered = @($changing | Where-Object { -not $_.Registered } | ForEach-Object { $_.Target.Source })
    if ($unregistered.Count -gt 0) {
        Invoke-Change ("stockctl packages register {0} {1}" -f $StateDir, ($unregistered -join ' ')) {
            $reg = Invoke-PackagesCli $Ctl (@('register', $StateDir) + $unregistered)
            Assert ($reg.ok -eq $true) "stockctl packages register: $($reg.reason) $($reg.detail)"
            foreach ($pkg in @($reg.packages)) { if ($pkg) { Log "  register: $($pkg.strategy) $($pkg.outcome) $($pkg.package_hash)" } }
        }
    }
    $superseded = New-Object System.Collections.Generic.List[string]
    foreach ($p in @($changing | Where-Object { $_.Kind -eq 'reversion' -and $_.Candidates -gt 0 })) {
        Invoke-Change ("stockctl packages supersede {0} {1} --by {2}" -f $StateDir, $p.Current, $p.Target.Version) {
            $sup = Invoke-PackagesCli $Ctl @('supersede', $StateDir, $p.Current, '--by', $p.Target.Version)
            if ($sup.ok -eq $true) {
                $superseded.Add(("{0} open candidate(s) of {1} closed SUPERSEDED by {2}" -f $sup.closed, $p.Current, $sup.by))
                $groups = (@($sup.closed_groups) | Where-Object { $_ } | ForEach-Object {
                    '{0}{1} x{2}' -f $_.state, $(if ($_.entry_state) { '/' + $_.entry_state } else { '' }), $_.count }) -join ', '
                Log ("  supersede: {0} ({1}); {2} linked by an earlier run; {3} past their scenario expiry at the instant (closed SUPERSEDED, not HORIZON_EXPIRED)" -f
                     $superseded[$superseded.Count - 1], $groups, $sup.previously_superseded, $sup.past_expiry)
            } elseif ($superseded.Count -gt 0) {
                Fail ("NOT ACTIVATED AFTER THE SUPERSESSION - DO NOT START THE RUNNER: {0}; the deployed versions are still the old ones - run step o again. Cause: stockctl packages supersede {1}: {2} {3}" -f
                      ($superseded -join '; '), $p.Current, $sup.reason, $sup.detail)
            } else {
                Fail "stockctl packages supersede $($p.Current): $($sup.reason) $($sup.detail)"
            }
        }
    }
    if ($WhatIfPreference) {
        $plan = Get-PackageSetTokens $members $Targets $Retire $hold $drop
        Log ("WHATIF: then every changed target's handover read again (clear) and stockctl packages activate {0} {1} --expected-revision {2}" -f $StateDir, ($plan -join ' '), $revision)
        return $null
    }
    try {
        foreach ($p in $changing) {
            $h = Invoke-PackagesCli $Ctl @('handover', $StateDir, $p.Target.Target)
            Assert ($h.ok -eq $true) "stockctl packages handover $($p.Target.Target) before activate: $($h.reason) $($h.detail)"
            if ($p.Kind -eq 'hold') {
                # The old version stays loaded: what it owns is admitted; the target must be registered.
                Assert ($h.target_registered -eq $true) "before activate $($p.Target.Target) is not registered"
                continue
            }
            # What the deployed version itself owns must be gone; a held version keeps its own.
            $heldLots = [int64]0; $heldCandidates = [int64]0
            foreach ($held in @($h.held)) { if ($held) { $heldLots += [int64]$held.open_lots; $heldCandidates += [int64]$held.open_candidates } }
            $left = (Get-OpenCandidateCount $h) - $heldCandidates
            $lots = [int64]$h.open_lots - $heldLots
            Assert ($left -eq 0 -and $lots -eq 0) "before activate the handover of $($p.Target.Target) reads $left open candidate(s) and $lots open lot(s) of the deployed version"
            $blocked = @(@($h.blocked_by) | Where-Object { $_ })
            Assert ($blocked.Count -eq 0) "before activate the handover of $($p.Target.Target) is blocked by: $($blocked -join '; ')"
        }
        $now = Invoke-PackagesCli $Ctl @('list', $StateDir)
        Assert ($now.ok -eq $true) "stockctl packages list before activate: $($now.reason) $($now.detail)"
        $nowRevision = if ($now.active) { [int64]$now.active.revision } else { [int64]0 }
        Assert ($nowRevision -eq $revision) "the active revision moved from $revision to $nowRevision while step o ran"
        $tokens = Get-PackageSetTokens $members $Targets $Retire $hold $drop
        Invoke-Change ("stockctl packages activate {0} {1} --expected-revision {2}" -f $StateDir, ($tokens -join ' '), $revision) {
            $act = Invoke-PackagesCli $Ctl (@('activate', $StateDir) + @($tokens) + @('--expected-revision', [string]$revision))
            Assert ($act.ok -eq $true) "stockctl packages activate: $($act.reason) $($act.detail)"
            Log "  activate: revision $($act.previous_revision) -> $($act.revision)"
        }
        $after = Invoke-PackagesCli $Ctl @('list', $StateDir)
        Assert ($after.ok -eq $true -and $null -ne $after.active) "stockctl packages list after activate: $($after.reason) $($after.detail)"
        $read = @(@($after.active.members) | Where-Object { $_ } | ForEach-Object { '{0}={1}' -f $_.strategy, $_.state })
        $want = @($tokens)
        Assert ((@($read | Sort-Object -CaseSensitive) -join ' ') -ceq (@($want | Sort-Object -CaseSensitive) -join ' ')) "after activate the registry reads '$($read -join ' ')', the set asked '$($want -join ' ')'"
        Log ("registry revision {0}: {1}" -f $after.active.revision, ($read -join ' '))
        return [pscustomobject]@{ Previous = $revision; Revision = [int64]$after.active.revision; Members = $read; Changed = $true }
    } catch {
        if ($superseded.Count -gt 0 -and "$_" -notmatch '^NOT ACTIVATED AFTER THE SUPERSESSION') {
            Fail ("NOT ACTIVATED AFTER THE SUPERSESSION - DO NOT START THE RUNNER: {0}; the deployed versions are still the old ones - run step o again. Cause: {1}" -f ($superseded -join '; '), "$_")
        }
        throw
    }
}
