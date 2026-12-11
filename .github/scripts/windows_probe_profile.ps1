param(
    [Parameter(Mandatory)][ValidateSet('acquire', 'release')][string]$Action,
    [Parameter(Mandatory)][string]$Root,
    [Parameter(Mandatory)][guid]$LeaseId,
    [ValidateSet('gemini', 'claude', 'codex')][string]$Provider = 'gemini'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Windows profile fixtures require a disposable GitHub-hosted runner'
}
$rootItem = Get-Item -LiteralPath $Root
if (!$rootItem.PSIsContainer -or ($rootItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Fixture root must be a regular directory'
}
function Set-ProbeStage([string]$stage) {
    if ($Action -eq 'acquire') { [IO.File]::WriteAllText((Join-Path $rootItem.FullName 'gemini-stage'), $stage) }
}
Set-ProbeStage 'windows-context'
$profileHome = [Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile)
$identity = [Security.Principal.WindowsIdentity]::GetCurrent().User
Set-ProbeStage 'windows-root-acl'
$rootAcl = Get-Acl -LiteralPath $rootItem.FullName
if ($rootAcl.Access.Count -ne 1 -or
    $rootAcl.Access[0].IdentityReference.Translate([Security.Principal.SecurityIdentifier]) -ne $identity) {
    throw 'Fixture root must have a private owner-only ACL'
}
$providerRoot = Join-Path $profileHome ".$Provider"
$leasePath = Join-Path $rootItem.FullName 'windows-profile-lease.json'
$marker = Join-Path $providerRoot '.aisw-probe-owner'
$nonce = $LeaseId.ToString()

if ($Action -eq 'acquire') {
    Set-ProbeStage 'windows-state-preflight'
    foreach ($path in @('.gemini', '.codex', '.claude', '.claude.json')) {
        if (Test-Path -LiteralPath (Join-Path $profileHome $path)) { throw 'Pre-existing provider state must not be modified' }
    }
    if (Test-Path -LiteralPath $leasePath) { throw 'A profile lease already exists' }
    New-Item -ItemType Directory -Path $providerRoot | Out-Null
    [IO.File]::WriteAllText($marker, $nonce)
    Set-ProbeStage 'windows-provider-acl'
    $acl = Get-Acl -LiteralPath $providerRoot
    $acl.SetAccessRuleProtection($true, $false)
    $acl.SetOwner($identity)
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        $identity, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow'))
    Set-Acl -LiteralPath $providerRoot -AclObject $acl
    $actual = Get-Acl -LiteralPath $providerRoot
    if (!$actual.AreAccessRulesProtected -or $actual.Access.Count -ne 1 -or
        $actual.Access[0].IdentityReference.Translate([Security.Principal.SecurityIdentifier]) -ne $identity) {
        throw 'Private provider ACL verification failed'
    }
    Set-ProbeStage 'windows-lease'
    @{ nonce = $nonce; home = $profileHome; sid = $identity.Value; run = $env:GITHUB_RUN_ID;
       attempt = $env:GITHUB_RUN_ATTEMPT; provider = $Provider } | ConvertTo-Json -Compress | Set-Content -LiteralPath $leasePath -Encoding utf8
    @{ home = $profileHome; isolation = 'disposable-hosted-os-profile-private-provider-directory';
       engineMajor = $PSVersionTable.PSVersion.Major } | ConvertTo-Json -Compress
} else {
    $lease = Get-Content -Raw -LiteralPath $leasePath | ConvertFrom-Json
    if ($lease.nonce -ne $nonce -or $lease.home -ne $profileHome -or $lease.sid -ne $identity.Value -or
        $lease.run -ne $env:GITHUB_RUN_ID -or $lease.attempt -ne $env:GITHUB_RUN_ATTEMPT -or $lease.provider -ne $Provider) {
        throw 'Profile lease does not belong to this runner and invocation'
    }
    $providerItem = Get-Item -LiteralPath $providerRoot
    if (!$providerItem.PSIsContainer -or ($providerItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        [IO.File]::ReadAllText($marker) -ne $nonce) { throw 'Profile ownership verification failed' }
    Remove-Item -LiteralPath $providerRoot -Recurse -Force
    if ($Provider -eq 'claude') {
        $sidecar = Join-Path $profileHome '.claude.json'
        if (Test-Path -LiteralPath $sidecar) {
            $item = Get-Item -LiteralPath $sidecar
            if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw 'Claude sidecar must be a regular file owned by this disposable invocation'
            }
            Remove-Item -LiteralPath $sidecar -Force
        }
    }
    Remove-Item -LiteralPath $leasePath
}
