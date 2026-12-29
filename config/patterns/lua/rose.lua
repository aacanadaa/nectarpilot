-- NectarPilot clean-room pattern: Rose Field.
-- A four-sided square sweep that nudges yaw after each lap.
-- @Settings {"position": "center", "yaw": 0, "pitch": 18, "length": 22, "width": 12, "repetitions": 4, "walkReturn": true}

SetName("Rose Field")
SetLength(22)
SetWidth(12)
SetRepetitions(4)
SetAlignment(11)
SetPitch(18)
SetShiftLock(true)

local function square(side)
    Walk(Direction.Forward, side)
    Sleep(70)
    Walk(Direction.Right, side)
    Sleep(70)
    Walk(Direction.Backward, side)
    Sleep(70)
    Walk(Direction.Left, side)
    Sleep(70)
end

for i = 1, Pattern.Repetitions do
    Status("rose lap " .. tostring(i))
    square(Pattern.Length)
    WalkAlign({ Direction.Forward, Direction.Right }, Pattern.Width / 4)
    SetYaw((i - 1) % 8)
end

SetShiftLock(false)
Status("rose field complete")
