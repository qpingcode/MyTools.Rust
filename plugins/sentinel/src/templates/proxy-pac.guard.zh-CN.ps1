# Sentinel Guard：保持 Windows 代理设置中的“Use setup script”开启，并使用下面的 PAC 地址。
# 每个字段的全部可选值，见 sn 中“新建 Guard”生成的模板。

# 代理设置在注册表中的位置，以及期望的 PAC 地址
$key      = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
$expected = {{url}}

@{
    Id       = '{{id}}'   # 由 Sentinel 生成；状态和历史按它保存，请不要修改
    Name     = {{name}}   # sn 列表中显示的名称
    Interval = '5m'       # 检查间隔：'30s'、'5m'、'1h' 等，最少 '30s'；不写则只在启动时检查
    Mode     = 'Auto'     # 'Auto' 自动修复 / 'Confirm' 等你确认 / 'Watch' 只报告
    Cooldown = '10m'      # 两次自动修复的最短间隔，写法同 Interval
    # Timeout = '20s'     # 单次 Check 或 Fix 的超时，默认 '20s'，最多 '25s'

    # 必须调用 Healthy 或 Unhealthy '原因'
    Check = {
        $url = (Get-ItemProperty -Path $key -ErrorAction SilentlyContinue).AutoConfigURL
        if ($url -eq $expected) { Healthy }
        else { Unhealthy "{{reason}}" }
    }

    # Check 发现问题时运行（Auto 模式），之后会再检查一次确认结果
    Fix = {
        Set-ItemProperty -Path $key -Name AutoConfigURL -Value $expected
    }
}
