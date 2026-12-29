-- NectarPilot clean-room pattern: Mountain Top.
-- Climbs the center route with jumps, then glides down with a parachute.
-- @Settings {"position": "mountain-top", "yaw": 0, "pitch": 30, "length": 40, "width": 8, "repetitions": 1, "walkReturn": true}

SetName("Mountain Top")
SetLength(40)
SetWidth(8)
SetRepetitions(1)
SetAlignment(12)
SetYaw(0)
SetPitch(30)
SetShiftLock(true)

for climb = 1, Pattern.Repetitions do
    Status("mountain climb " .. tostring(climb))
    KeyDown(Key.W)
    Walk(Direction.Forward, Pattern.Length / 2)
    Jump()
    Sleep(120)
    Walk(Direction.Forward, Pattern.Length / 2)
    KeyUp(Key.W)
    KeyPress(Key.Space, 40)
    SleepAlign(100)
end

Status("mountain glide")
Parachute()
WalkAsync(Direction.Backward, Pattern.Length)
SleepStuds(Pattern.Width / 2)
SetShiftLock(false)
Status("mountain complete")
