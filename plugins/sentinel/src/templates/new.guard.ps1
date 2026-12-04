# Sentinel guard. Sentinel runs Check on a schedule; Check must call Healthy or Unhealthy "reason".
#   Interval: '30s', '5m', '1h'... Leave it out to check only when MyTools starts.
#   Mode:     'Auto' fixes at once (at most once per Cooldown, default '10m'),
#             'Confirm' waits for you to choose Fix, 'Watch' only reports.
#   Timeout:  how long Check or Fix may take, default '20s', at most '25s'.
# Variables set above the @{ } are visible inside Check and Fix.

@{
    Id       = '{{id}}'
    Name     = '{{id}}'
    Interval = '5m'
    Mode     = 'Watch'

    Check = {
        if ($true) { Healthy } else { Unhealthy 'What is wrong' }
    }

    # Fix = {
    #     # Put things right here; Sentinel checks again afterwards.
    # }
}
