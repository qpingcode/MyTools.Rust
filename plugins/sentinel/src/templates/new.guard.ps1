# ─────────────────────────────────────────────────────────────────────────────
# Sentinel guard script
#   - Sentinel runs Check when MyTools starts, when this script is saved, and then every Interval.
#   - When Check finds a problem, Mode decides whether Fix runs; after a fix Check runs again to confirm.
#   - Saved changes are reloaded within seconds. A script with a mistake shows in red in sn, with the reason.
#   - Keep this file in UTF-8 with BOM, or non-ASCII text breaks in Windows PowerShell 5.1.
# ─────────────────────────────────────────────────────────────────────────────

# Variables set before the @{ } can be used in Check and Fix, for example:
#   $path = 'C:\Temp\flag.txt'
# This code runs every time the guard is loaded, checked or fixed: set variables only, never change
# the system here.

@{
    # Id (required): identifies this guard; its latest state and history are kept under it.
    #   Sentinel generated it; do not change it. A copy of this script made into another guard needs
    #   a new Id, e.g. from [guid]::NewGuid() in PowerShell.
    #   Letters, digits, - and _ only, at most 64 characters, unique among the guards.
    Id       = '{{id}}'

    # Name (optional): the name shown in sn. Without it, the Id is shown.
    Name     = '{{name}}'

    # Interval (optional): how often to check.
    #   A whole number and a unit, s seconds, m minutes or h hours: '30s', '5m', '1h', '24h';
    #   a number alone is seconds. At least '30s'. Not supported: '1h30m' (write '90m'), '1.5h',
    #   '1d' (write '24h').
    #   Without it: checked only when MyTools starts and after this script changes.
    Interval = '5m'

    # Mode (optional): what happens when Check finds a problem. 'Confirm' when left out.
    #   'Auto'     run Fix at once (limited by Cooldown)
    #   'Confirm'  show "waiting for you to fix" until you choose Fix now in sn
    #   'Watch'    report only, never fix
    #   Without a Fix, every mode only reports.
    Mode     = 'Watch'

    # Cooldown (optional): in 'Auto' mode, the least time between two automatic fixes. '10m' when
    #   left out. Written like Interval, with no minimum. A failed fix counts as a fix.
    #   Fix now in sn ignores it, and checks go on as usual while it lasts.
    # Cooldown = '10m'

    # Timeout (optional): how long one Check or Fix may run. '20s' when left out, at most '25s'
    #   (longer values become '25s'). A run that times out is stopped and counts as a failed check,
    #   which never starts a fix.
    # Timeout  = '20s'

    # Check (required): looks at the current state and must end by calling one of:
    #   Healthy                 all is well
    #   Unhealthy 'reason'      something is wrong; the reason is shown in sn, so say what
    #   Throwing, calling neither or timing out counts as a failed check, which never starts a fix.
    #   $ErrorActionPreference is 'Stop': add -ErrorAction SilentlyContinue to commands allowed to fail.
    Check = {
        if ($true) { Healthy } else { Unhealthy 'What is wrong' }
    }

    # Fix (optional): puts things right. It is done when it does not throw; Sentinel then runs Check
    #   again to confirm. Remove the # from the three lines below to use it.
    # Fix = {
    #     # Change the system here
    # }
}
