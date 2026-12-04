# Sentinel guard: keeps "Use setup script" in the Windows proxy settings on, with this address.
# Check must call Healthy or Unhealthy "reason"; with Mode = 'Auto', Fix runs when it is unhealthy.
$key      = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
$expected = {{url}}

@{
    Id       = 'proxy-pac'
    Name     = {{name}}
    Interval = '5m'
    Mode     = 'Auto'
    Cooldown = '10m'

    Check = {
        $url = (Get-ItemProperty -Path $key -ErrorAction SilentlyContinue).AutoConfigURL
        if ($url -eq $expected) { Healthy }
        else { Unhealthy "{{reason}}" }
    }

    Fix = {
        Set-ItemProperty -Path $key -Name AutoConfigURL -Value $expected
    }
}
