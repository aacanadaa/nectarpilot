-- NectarPilot clean-room pattern: Squares Drift.
-- Lays down offset squares whose stride grows with Pattern.Iteration.
-- @Settings {"position": "center", "yaw": 1, "pitch": 20, "length": 20, "width": 20, "repetitions": 4, "seconds": 12}

SetName("Squares Drift")
SetLength(20)
SetWidth(20)
SetRepetitions(4)
SetAlignment(6)
SetYaw(1)
SetPitch(20)
SetShiftLock(true)

local sides = {
    Direction.Forward,
    Direction.Right,
    Direction.Backward,
    Direction.Left,
}

for lap = 1, Pattern.Repetitions do
    local drift = Pattern.Iteration * 4 + (lap - 1) * 3
    Status(string.format("squares drift %d/%d", lap, Pattern.Repetitions))
    for index, direction in ipairs(sides) do
        local stride = Pattern.Length / 4 + (index - 1) * drift
        Walk(direction, stride > 1 and stride or 1)
        Sleep(40)
    end
    SleepAlign(70)
    SetYaw((lap + 1) % 8)
end

SetShiftLock(false)
Status("squares drift complete")
