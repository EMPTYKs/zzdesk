import 'package:flutter/material.dart';
import '../../common.dart';
import '../../models/device_workspace_model.dart';
import '../../models/platform_model.dart';
import 'app_design.dart';
import 'brand_icon.dart';

final localDeviceWorkspaceStore = DeviceWorkspaceStore(
  read: () => bind.getLocalFlutterOption(k: DeviceWorkspaceStore.optionKey),
  write: (value) =>
      bind.setLocalFlutterOption(k: DeviceWorkspaceStore.optionKey, v: value),
);

class DeviceWorkspaceResult {
  const DeviceWorkspaceResult.assigned()
      : connectId = null,
        assigned = true;
  const DeviceWorkspaceResult.connect(this.connectId) : assigned = false;
  final String? connectId;
  final bool assigned;
}

/// Use exactly the same normal connection flow as the existing peer card.
/// Membership is independent of existing favorites, aliases and recent lists.
Future<bool> showDeviceWorkspace(BuildContext context,
    {Iterable<String> addIds = const []}) async {
  final directory = <String, String>{};
  for (final source in [
    gFFI.recentPeersModel,
    gFFI.favoritePeersModel,
    gFFI.lanPeersModel,
  ]) {
    for (final peer in source.peers) {
      if (!DeviceWorkspace.validId(peer.id)) continue;
      final label = peer.alias.isNotEmpty
          ? peer.alias
          : (peer.hostname.isNotEmpty ? peer.hostname : peer.id);
      directory.putIfAbsent(peer.id, () => label);
    }
  }
  final result = await showDialog<DeviceWorkspaceResult>(
    context: context,
    barrierDismissible: false,
    builder: (_) => DeviceWorkspaceDialog(
      store: localDeviceWorkspaceStore,
      directory: directory,
      addIds: addIds,
    ),
  );
  if (result?.connectId != null && context.mounted) {
    connect(context, result!.connectId!, password: '', isSharedPassword: false);
  }
  return result?.assigned ?? false;
}

class DeviceWorkspaceDialog extends StatefulWidget {
  DeviceWorkspaceDialog({
    super.key,
    required this.store,
    required this.directory,
    Iterable<String> addIds = const [],
  }) : addIds = Set.unmodifiable(addIds.where(DeviceWorkspace.validId));

  final DeviceWorkspaceStore store;

  /// Current peer labels are display-only; only the map keys are persisted.
  final Map<String, String> directory;
  final Set<String> addIds;

  @override
  State<DeviceWorkspaceDialog> createState() => _DeviceWorkspaceDialogState();
}

class _DeviceWorkspaceDialogState extends State<DeviceWorkspaceDialog> {
  DeviceWorkspace? _data;
  String? _group;
  String? _error;
  bool _busy = true;
  bool get _assigning => widget.addIds.isNotEmpty;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final data = await widget.store.load();
      if (!mounted) return;
      setState(() {
        _data = data;
        _busy = false;
        _error = null;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = 'Unable to load device groups';
      });
    }
  }

  Future<bool> _edit(DeviceWorkspace Function(DeviceWorkspace) change) async {
    if (_busy || _data == null) return false;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final next = await widget.store.update(change);
      if (!mounted) return false;
      setState(() => _data = next);
      return true;
    } catch (_) {
      if (mounted) {
        setState(() => _error = 'Unable to save device groups');
      }
      return false;
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<String?> _nameDialog({String? current}) => showDialog<String>(
        context: context,
        builder: (_) => _GroupNameDialog(current: current),
      );

  Future<void> _create() async {
    final name = await _nameDialog();
    if (name == null || !mounted) return;
    if (await _edit((data) => data.create(name, widget.addIds)) && mounted) {
      if (_assigning) {
        Navigator.pop(context, const DeviceWorkspaceResult.assigned());
      } else {
        setState(() => _group = name);
      }
    }
  }

  Future<void> _select(String name) async {
    if (_assigning) {
      if (await _edit((data) => data.addMembers(name, widget.addIds)) &&
          mounted) {
        Navigator.pop(context, const DeviceWorkspaceResult.assigned());
      }
    } else {
      setState(() {
        _group = name;
        _error = null;
      });
    }
  }

  Future<void> _rename(String group) async {
    final name = await _nameDialog(current: group);
    if (name == null || !mounted) return;
    if (await _edit((data) => data.rename(group, name)) && mounted) {
      setState(() => _group = name);
    }
  }

  Future<void> _delete(String group) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(translate('Delete group')),
        content: Text(translate(
            'Only the group is removed. Devices and favorites are kept.')),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: Text(translate('Cancel'))),
          TextButton(
              onPressed: () => Navigator.pop(context, true),
              child: Text(translate('Delete'))),
        ],
      ),
    );
    if (confirmed == true &&
        mounted &&
        await _edit((data) => data.delete(group)) &&
        mounted) {
      setState(() => _group = null);
    }
  }

  Widget _groups(DeviceWorkspace data) {
    if (data.groups.isEmpty) {
      return AppEmptyState(
        message: translate('No device groups yet'),
        icon: ZZDeskGlyph.folder,
      );
    }
    return ListView.builder(
      key: const ValueKey('device-workspace-groups'),
      shrinkWrap: true,
      primary: false,
      itemCount: data.groups.length,
      itemBuilder: (context, index) {
        final group = data.groups.entries.elementAt(index);
        return ListTile(
          leading: const ZZDeskIcon(ZZDeskGlyph.folder, size: 20),
          title: Text(group.key, maxLines: 2, overflow: TextOverflow.ellipsis),
          subtitle: Text('${group.value.length} ${translate('Devices')}'),
          trailing: const ZZDeskIcon(ZZDeskGlyph.chevronRight, size: 16),
          enabled: !_busy,
          onTap: () => _select(group.key),
        );
      },
    );
  }

  Future<void> _addKnownDevices(String group, Set<String> members) async {
    final added = await showDialog<Set<String>>(
      context: context,
      builder: (_) => _GroupDevicePicker(
        directory: widget.directory.entries
            .where((entry) => !members.contains(entry.key)),
      ),
    );
    if (added == null || added.isEmpty || !mounted) return;
    await _edit((data) => data.addMembers(group, added));
  }

  Widget _members(String group, Set<String> members) {
    // Actions and rows share one scrollable region. A short landscape display
    // or enlarged system text must not squeeze all rows out of the viewport.
    return CustomScrollView(
      key: const ValueKey('device-workspace-members'),
      slivers: [
        SliverToBoxAdapter(
          child: Wrap(
            spacing: AppSpacing.sm,
            children: [
              TextButton.icon(
                onPressed: _busy ? null : () => _rename(group),
                icon: const ZZDeskIcon(ZZDeskGlyph.edit, size: 17),
                label: Text(translate('Rename')),
              ),
              TextButton.icon(
                onPressed: _busy ? null : () => _delete(group),
                icon: const ZZDeskIcon(ZZDeskGlyph.delete, size: 17),
                label: Text(translate('Delete group')),
              ),
              TextButton.icon(
                onPressed: _busy ||
                        !widget.directory.keys
                            .any((id) => !members.contains(id))
                    ? null
                    : () => _addKnownDevices(group, members),
                icon: const ZZDeskIcon(ZZDeskGlyph.folderPlus, size: 17),
                label: Text(translate('Add devices')),
              ),
            ],
          ),
        ),
        if (members.isEmpty)
          SliverToBoxAdapter(
              child:
                  AppEmptyState(message: translate('No devices in this group')))
        else
          SliverList(
            delegate: SliverChildBuilderDelegate((context, index) {
              final id = members.elementAt(index);
              final label = widget.directory[id] ?? id;
              void connectDevice() =>
                  Navigator.pop(context, DeviceWorkspaceResult.connect(id));
              return LayoutBuilder(builder: (context, constraints) {
                final wide = constraints.maxWidth >= 280 &&
                    MediaQuery.textScalerOf(context).scale(14) <= 20;
                return KeyedSubtree(
                  key: ValueKey('workspace-device-$id'),
                  child: ListTile(
                    contentPadding: EdgeInsets.symmetric(
                        horizontal: wide ? AppSpacing.sm : 0),
                    leading: wide
                        ? const ZZDeskIcon(ZZDeskGlyph.display, size: 20)
                        : null,
                    title: Text(label,
                        maxLines: 2, overflow: TextOverflow.ellipsis),
                    subtitle: label == id ? null : Text(id),
                    onTap: _busy ? null : connectDevice,
                    trailing: Wrap(
                      children: [
                        if (wide)
                          IconButton(
                            key: ValueKey('workspace-connect-$id'),
                            tooltip: translate('Connect'),
                            onPressed: _busy ? null : connectDevice,
                            icon: const ZZDeskIcon(ZZDeskGlyph.connection,
                                size: 20),
                          ),
                        IconButton(
                          key: ValueKey('workspace-remove-$id'),
                          tooltip: translate('Remove from group'),
                          onPressed: _busy
                              ? null
                              : () =>
                                  _edit((data) => data.removeMember(group, id)),
                          icon: const ZZDeskIcon(ZZDeskGlyph.minus, size: 18),
                        ),
                      ],
                    ),
                  ),
                );
              });
            }, childCount: members.length),
          ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final groups = _data?.groups;
    final group = groups?.containsKey(_group) == true ? _group : null;
    final size = MediaQuery.sizeOf(context);
    return PopScope(
      canPop: !_busy,
      child: AlertDialog(
        title: Row(children: [
          if (group != null)
            IconButton(
              tooltip: translate('Back'),
              onPressed: _busy ? null : () => setState(() => _group = null),
              icon: const ZZDeskIcon(ZZDeskGlyph.chevronLeft, size: 20),
            ),
          Expanded(
              child: Text(
                  group ??
                      translate(
                          _assigning ? 'Add to device group' : 'Device groups'),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis)),
        ]),
        content: SizedBox(
          width: 460,
          height: (size.height * 0.48).clamp(160.0, 400.0).toDouble(),
          child: Column(children: [
            if (_error != null)
              Padding(
                padding: const EdgeInsets.only(bottom: AppSpacing.sm),
                child: Text(translate(_error!),
                    style:
                        TextStyle(color: Theme.of(context).colorScheme.error)),
              ),
            if (_data == null)
              Expanded(
                child: Center(
                  child: _busy
                      ? const AppLoading()
                      : TextButton(
                          onPressed: () {
                            setState(() => _busy = true);
                            _load();
                          },
                          child: Text(translate('Retry'))),
                ),
              )
            else
              Expanded(
                  child: group == null
                      ? _groups(_data!)
                      : _members(group, groups![group]!)),
          ]),
        ),
        actions: [
          TextButton(
              onPressed: _busy ? null : () => Navigator.pop(context),
              child: Text(translate('Close'))),
          if (group == null && _data != null)
            TextButton.icon(
                key: const ValueKey('workspace-create-group'),
                onPressed: _busy || groups!.length >= DeviceWorkspace.maxGroups
                    ? null
                    : _create,
                icon: const ZZDeskIcon(ZZDeskGlyph.folderPlus, size: 18),
                label: Text(translate('New group'))),
        ],
      ),
    );
  }
}

class _GroupNameDialog extends StatefulWidget {
  const _GroupNameDialog({this.current});
  final String? current;
  @override
  State<_GroupNameDialog> createState() => _GroupNameDialogState();
}

class _GroupNameDialogState extends State<_GroupNameDialog> {
  late final TextEditingController _controller =
      TextEditingController(text: widget.current ?? '');
  bool get _valid => DeviceWorkspace.validName(_controller.text.trim());

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: Text(translate(widget.current == null ? 'New group' : 'Rename')),
        content: TextField(
          key: const ValueKey('workspace-group-name'),
          autofocus: true,
          controller: _controller,
          maxLength: DeviceWorkspace.maxNameLength,
          onChanged: (_) => setState(() {}),
          onSubmitted: (_) {
            if (_valid) Navigator.pop(context, _controller.text.trim());
          },
          decoration: InputDecoration(hintText: translate('Group name')),
        ),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(context),
              child: Text(translate('Cancel'))),
          TextButton(
              key: const ValueKey('workspace-save-name'),
              onPressed: _valid
                  ? () => Navigator.pop(context, _controller.text.trim())
                  : null,
              child: Text(translate('OK'))),
        ],
      );
}

class _GroupDevicePicker extends StatefulWidget {
  _GroupDevicePicker({required Iterable<MapEntry<String, String>> directory})
      : directory = directory.toList();
  final List<MapEntry<String, String>> directory;
  @override
  State<_GroupDevicePicker> createState() => _GroupDevicePickerState();
}

class _GroupDevicePickerState extends State<_GroupDevicePicker> {
  final _selected = <String>{};
  @override
  Widget build(BuildContext context) => AlertDialog(
        title: Text(translate('Add devices')),
        content: SizedBox(
          width: 420,
          height: (MediaQuery.sizeOf(context).height * 0.4)
              .clamp(150.0, 350.0)
              .toDouble(),
          child: ListView.builder(
            itemCount: widget.directory.length,
            itemBuilder: (context, index) {
              final entry = widget.directory[index];
              return CheckboxListTile(
                title: Text(entry.value,
                    maxLines: 2, overflow: TextOverflow.ellipsis),
                subtitle: entry.value == entry.key ? null : Text(entry.key),
                value: _selected.contains(entry.key),
                onChanged: (checked) => setState(() {
                  if (checked == true) {
                    _selected.add(entry.key);
                  } else {
                    _selected.remove(entry.key);
                  }
                }),
              );
            },
          ),
        ),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(context),
              child: Text(translate('Cancel'))),
          TextButton(
              onPressed: _selected.isEmpty
                  ? null
                  : () => Navigator.pop(context, _selected),
              child: Text(translate('Add'))),
        ],
      );
}
