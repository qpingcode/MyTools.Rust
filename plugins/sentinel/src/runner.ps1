# Runs one action of a Sentinel guard script and prints the result as one marked JSON line.
# The Sentinel plugin writes this file when it starts; changes made here are overwritten.
param(
    [Parameter(Mandatory)][string] $SentinelGuard,
    [Parameter(Mandatory)][ValidateSet('describe', 'check', 'fix')][string] $SentinelAction
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$script:SentinelHealth = $null

function Healthy {
    $script:SentinelHealth = @{ status = 'healthy' }
}

function Unhealthy {
    param([Parameter(Mandatory, Position = 0)][string] $Reason)
    $script:SentinelHealth = @{ status = 'unhealthy'; reason = $Reason }
}

function Write-SentinelResult($Result) {
    [Console]::Out.WriteLine('@@sentinel ' + ($Result | ConvertTo-Json -Compress))
}

function ConvertTo-SentinelText($Value) {
    if ($null -eq $Value) { $null } else { [string]$Value }
}

try {
    # Dot-sourced, so the variables the guard sets are visible to its Check and Fix blocks.
    $SentinelOutput = @(. $SentinelGuard)
    $SentinelDefinition = if ($SentinelOutput.Count) { $SentinelOutput[-1] }
    if ($SentinelDefinition -isnot [hashtable]) {
        throw 'The guard script must end with a hashtable: @{ Id = ...; Check = { ... } }'
    }
    switch ($SentinelAction) {
        'describe' {
            Write-SentinelResult @{
                status   = 'described'
                id       = ConvertTo-SentinelText $SentinelDefinition.Id
                name     = ConvertTo-SentinelText $SentinelDefinition.Name
                interval = ConvertTo-SentinelText $SentinelDefinition.Interval
                mode     = ConvertTo-SentinelText $SentinelDefinition.Mode
                cooldown = ConvertTo-SentinelText $SentinelDefinition.Cooldown
                timeout  = ConvertTo-SentinelText $SentinelDefinition.Timeout
                hasCheck = $SentinelDefinition.Check -is [scriptblock]
                hasFix   = $SentinelDefinition.Fix -is [scriptblock]
            }
        }
        'check' {
            $null = & $SentinelDefinition.Check
            if ($null -eq $script:SentinelHealth) {
                throw 'Check must call Healthy or Unhealthy "reason".'
            }
            Write-SentinelResult $script:SentinelHealth
        }
        'fix' {
            if ($SentinelDefinition.Fix -isnot [scriptblock]) { throw 'This guard has no Fix.' }
            $null = & $SentinelDefinition.Fix
            Write-SentinelResult @{ status = 'fixed' }
        }
    }
} catch {
    Write-SentinelResult @{ status = 'error'; message = $_.Exception.Message }
}
