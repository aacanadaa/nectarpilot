-- NectarPilot clean-room pattern: Spider Field.
-- Radial spokes from the center with async return walks.
-- @Settings {"position": "center", "yaw": 0, "pitch": 16, "length": 26, "width": 26, "repetitions": 4, "backpackPercent": 85}

SetName("Spider Field")
SetLength(26)
SetWidth(26)
SetRepetitions(4)
SetAlignment(13)
SetYaw(0)
SetPitch(16)
SetShiftLock(true)

local spokes = {
    Direction.Forward,
    Direction.Right,
    Direction.Backward,
    Direction.Left,
}

for spoke = 1, Pattern.Repetitions do
    local direction = spokes[((spoke - 1) % #spokes) + 1]
    Status(string.format("spider spoke %d/%d", spoke, Pattern.Repetitions))
    SetYaw((spoke * 2) % 8)
    WalkAsync(direction, Pattern.Length / 2)
    Sleep(50)
    KeyDown(Key.E)
    WalkAlign(Direction.Forward, Pattern.Width / 8)
    KeyUp(Key.E)
    Walk(direction, Pattern.Length / 4)
end

SetShiftLock(false)
Status("spider complete")
