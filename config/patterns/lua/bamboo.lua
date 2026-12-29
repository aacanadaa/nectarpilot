-- NectarPilot clean-room pattern: Bamboo.
-- Long back-and-forth stalks with jump transitions at each end.
-- @Settings {"position": "bottom", "yaw": 1, "pitch": 10, "length": 36, "width": 10, "repetitions": 2, "seconds": 14}

SetName("Bamboo")
SetLength(36)
SetWidth(10)
SetRepetitions(2)
SetAlignment(16)
SetYaw(1)
SetPitch(10)
SetShiftLock(true)

local function stalk(distance)
    Walk(Direction.Forward, distance)
    Sleep(100)
    KeyPress(Key.E, 25)
    Walk(Direction.Backward, distance)
    Sleep(100)
end

for i = 1, Pattern.Repetitions do
    Status("bamboo stalk " .. tostring(i))
    stalk(Pattern.Length)
    Walk(Direction.Right, Pattern.Width)
    Jump()
end

WalkAsync(Direction.Left, Pattern.Width * Pattern.Repetitions)
SleepAlign(150)
Status("bamboo complete")
